//! Which repository a folder belongs to, with real repositories.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::*;
use vanish_workspace::identity::RepositoryIdentities;

fn repository(remotes: &[(&str, &str)]) -> Temp {
    let folder = temp();
    run_git(&folder.path, &["init"]);
    for (name, url) in remotes {
        run_git(&folder.path, &["remote", "add", name, url]);
    }
    folder
}

/// Stands in for `Host github.com-personal` / `HostName github.com` in the ssh config.
fn identities() -> RepositoryIdentities {
    RepositoryIdentities::with_ssh_config(
        git(),
        Box::new(|destination| {
            let host = destination.rsplit('@').next().unwrap_or(destination);
            let resolved = if host == "github.com-personal" {
                "github.com"
            } else {
                host
            };
            Some(format!("user git\nhostname {resolved}\nport 22\n"))
        }),
    )
}

fn identity(cwd: &str) -> Option<serde_json::Value> {
    let found = identities().resolve(cwd, false).unwrap();
    found.map(|identity| serde_json::to_value(identity).unwrap())
}

#[test]
fn spellings_of_a_github_remote_give_one_identity() {
    let project = repository(&[("origin", "git@github.com:AcmeTools/harbor.git")]);
    let found = identity(&project.path).unwrap();
    assert_eq!(found["canonicalKey"], "github.com/acmetools/harbor");
    assert_eq!(found["displayName"], "AcmeTools/harbor");
    assert_eq!(found["provider"], "github");
    assert_eq!(found["owner"], "AcmeTools");
    assert_eq!(found["name"], "harbor");
    assert_eq!(found["locator"]["remoteName"], "origin");
    // A subfolder names the top of the checkout; the Git folder is no project.
    let inner = mkdir(&project.path, "inner");
    assert_eq!(identity(&inner).unwrap()["rootPath"], found["rootPath"]);
    assert_eq!(identity(&at(&project.path, ".git")), None);

    let alias = repository(&[("origin", "git@github.com-personal:owner/repo.git")]);
    let found = identity(&alias.path).unwrap();
    assert_eq!(found["canonicalKey"], "github.com/owner/repo");
    assert_eq!(
        found["locator"]["remoteUrl"],
        "git@github.com-personal:owner/repo.git"
    );
}

#[test]
fn the_move_picker_drops_a_remote_that_changed_or_was_removed() {
    let project = repository(&[("origin", "https://github.com/acme/demo.git")]);
    let resolver = identities();
    let shown = || {
        resolver
            .for_picker(&project.path)
            .unwrap()
            .map(|one| one.canonical_key)
    };
    assert_eq!(shown().as_deref(), Some("github.com/acme/demo"));
    assert_eq!(shown().as_deref(), Some("github.com/acme/demo"));
    run_git(
        &project.path,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/acme/another.git",
        ],
    );
    assert_eq!(shown().as_deref(), Some("github.com/acme/another"));
    resolver.invalidate(&project.path);
    assert!(resolver.known(&project.path).is_none());
    run_git(&project.path, &["remote", "remove", "origin"]);
    assert!(shown().is_none());
}

#[test]
fn a_fork_reads_as_its_upstream_and_logins_stay_out() {
    let project = repository(&[
        (
            "origin",
            "https://me:origin-secret@github.com/me/harbor.git",
        ),
        (
            "upstream",
            "https://x-access-token:upstream-secret@github.com/AcmeTools/harbor.git?token=query-secret",
        ),
    ]);
    let found = identity(&project.path).unwrap();
    assert_eq!(
        found["locator"]["remoteUrl"],
        "https://github.com/AcmeTools/harbor.git"
    );
    assert_eq!(
        found["origin"]["remoteUrl"],
        "https://github.com/me/harbor.git"
    );
    assert_eq!(found["origin"]["canonicalKey"], "github.com/me/harbor");
    assert!(!found.to_string().contains("secret"), "{found}");

    // `gh repo set-default` on the fork.
    run_git(
        &project.path,
        &["config", "remote.origin.gh-resolved", "base"],
    );
    let marked = identity(&project.path).unwrap();
    assert_eq!(marked["canonicalKey"], "github.com/me/harbor");
}

#[test]
fn a_github_mirror_does_not_replace_the_original_forge() {
    let project = repository(&[
        (
            "origin",
            "https://user:secret@forge.example:3000/Forge/Team/Repo.git?token=secret#secret",
        ),
        ("upstream", "https://github.com/Team/Repo.git"),
    ]);
    run_git(
        &project.path,
        &["config", "remote.upstream.gh-resolved", "base"],
    );
    let found = identity(&project.path).unwrap();
    assert_eq!(found["locator"]["remoteName"], "origin");
    assert_eq!(found["canonicalKey"], "forge.example:3000/Forge/team/repo");
    // On the other computer gt resolved this web page from its SSH host.
    let key = vanish_workspace::identity::web_key("https://forge.example:3000/Forge/team/repo");
    assert_eq!(found["canonicalKey"], key);
    assert_eq!(found["displayName"], "Forge/Team/Repo");
    assert_eq!(found["owner"], "Team");
    assert!(!found.to_string().contains("secret"));
    for (url, key) in [
        (
            "https://forge.example:3001/Forge/Team/Repo",
            "forge.example:3001/Forge/team/repo",
        ),
        (
            "https://forge.example:3000/forge/Team/Repo",
            "forge.example:3000/forge/team/repo",
        ),
        (
            "ssh://git@forge.example:2222/Team/Repo",
            "forge.example:2222/team/repo",
        ),
    ] {
        run_git(&project.path, &["remote", "set-url", "origin", url]);
        assert_eq!(identity(&project.path).unwrap()["canonicalKey"], key);
        assert_ne!(found["canonicalKey"], key);
    }
}

#[test]
fn a_linked_worktree_uses_the_same_primary_and_never_falls_back_to_the_mirror() {
    let project = repository(&[
        ("origin", "https://github.com/team/repo.git"),
        ("forge", "https://forge.example/team/repo.git"),
    ]);
    run_git(
        &project.path,
        &["config", "remote.origin.gh-resolved", "base"],
    );
    run_git(
        &project.path,
        &["commit", "-q", "--allow-empty", "-m", "root"],
    );
    let other = temp();
    let linked = at(&other.path, "linked checkout");
    run_git(
        &project.path,
        &["worktree", "add", "-q", "-b", "feature", &linked],
    );
    let resolver = identities();
    let key = |folder: &str| {
        resolver
            .for_picker(folder)
            .unwrap()
            .map(|one| one.canonical_key)
    };
    assert_eq!(key(&project.path).as_deref(), Some("github.com/team/repo"));
    run_git(
        &linked,
        &["config", "--local", "vanish.primaryRemote", "forge"],
    );
    run_git(
        &linked,
        &["config", "--local", "vanish.mirrorRemote", "origin"],
    );
    assert_eq!(
        resolver
            .resolve(&project.path, false)
            .unwrap()
            .unwrap()
            .canonical_key,
        "forge.example/team/repo"
    );
    for folder in [&project.path, &linked] {
        assert_eq!(key(folder).as_deref(), Some("forge.example/team/repo"));
    }
    run_git(&project.path, &["remote", "remove", "forge"]);
    assert_eq!(key(&linked), None);
    assert_eq!(key(&project.path), None);
}

#[test]
fn folders_without_a_remote_have_no_identity_until_asked_again() {
    let project = repository(&[]);
    let resolver = identities();
    assert_eq!(resolver.resolve(&project.path, false).unwrap(), None);
    assert_eq!(
        resolver.resolve(&at(&project.path, "gone"), false).unwrap(),
        None
    );
    let plain = temp();
    assert_eq!(resolver.resolve(&plain.path, false).unwrap(), None);
    let local = repository(&[("origin", "../elsewhere")]);
    assert_eq!(resolver.resolve(&local.path, false).unwrap(), None);

    run_git(
        &project.path,
        &[
            "remote",
            "add",
            "origin",
            "https://gitlab.com/group/sub/project.git",
        ],
    );
    assert_eq!(resolver.resolve(&project.path, false).unwrap(), None);
    let found = resolver.resolve(&project.path, true).unwrap().unwrap();
    assert_eq!(found.name.as_deref(), Some("project"));
    assert_eq!(found.provider, None);
}
