//! The skills that lie in a project's folder, as the composer lists them: with the real program, the
//! client of the apps and stand-ins for the vendors' programs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/computers.rs"]
mod computers;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/fakes.rs"]
mod fakes;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;

use std::path::Path;

use computers::{Computer, git, wait};
use serde_json::json;
use vanish_client::composer::{
    Marker, Place, Selection, ShownFolder, skill_file, skill_text, suggest,
};
use vanish_client::contracts::methods as m;
use vanish_client::{Client, Phase, ServerKey, ServerTarget};

fn put_skill(folder: &Path, tool: &str, name: &str) {
    let skill = folder.join(tool).join("skills").join(name);
    std::fs::create_dir_all(&skill).unwrap();
    let text = format!("---\nname: {name}\ndescription: Does {name}\n---\nTidy the berths.\n");
    std::fs::write(skill.join("SKILL.md"), text).unwrap();
}

/// A computer with a repository that has a skill for each vendor.
fn computer(name: &str) -> Computer {
    let computer = Computer::with_vendors(name);
    let project = computer.folders.path("project");
    for (tool, skill) in [
        (".claude", "for-claude"),
        (".codex", "for-codex"),
        (".agents", "for-agents"),
    ] {
        put_skill(&project, tool, skill);
    }
    git(&project, &["init", "--quiet"]);
    git(&project, &["add", "."]);
    git(&project, &["commit", "--quiet", "-m", "first"]);
    let peer = computer.peer();
    let antigravity = json!({ "antigravity": { "driver": "antigravity", "enabled": true } });
    let patch = json!({ "patch": { "providerInstances": antigravity } });
    peer.call::<m::ServerUpdateSettings>(patch).unwrap();
    peer.create_project(&project);
    computer
}

/// A composer that writes in a folder of a server.
struct Composer<'a> {
    client: &'a Client,
    server: &'a ServerKey,
    selection: Selection,
    folder: String,
    shown: ShownFolder,
}

impl<'a> Composer<'a> {
    fn open(client: &'a Client, server: &'a ServerKey, account: &str, folder: &Path) -> Self {
        let selection = Selection {
            instance: account.to_owned(),
            ..Selection::default()
        };
        Self {
            client,
            server,
            selection,
            folder: folder.to_str().unwrap().to_owned(),
            shown: ShownFolder::default(),
        }
    }

    /// The names after `$` or `/`.
    fn lists(&self, marker: Marker) -> Vec<String> {
        let server = self.client.server(self.server).unwrap();
        let place = Place {
            chat: None,
            config: server.config.as_deref(),
            selection: Some(&self.selection),
            folder: Some(&self.folder),
            skills_are_commands: true,
        };
        let found = suggest(place, marker, "", true).into_iter();
        found.map(|suggestion| suggestion.label).collect()
    }

    /// Hears what changed, as an open one does, until it lists the skill.
    fn wait_for(&mut self, skill: &str) {
        let listed = format!("{} does not list {skill}", self.selection.instance);
        wait(&listed, || {
            let server = self.client.server(self.server)?;
            let selection = Some(&self.selection);
            let folder = Some(self.folder.as_str());
            self.shown.show(self.client, &server, selection, folder);
            let is_there = |marker| self.lists(marker).iter().any(|name| name == skill);
            (is_there(Marker::Skill) && is_there(Marker::Command)).then_some(())
        });
    }
}

#[test]
fn each_provider_lists_the_skills_of_the_project_here_and_on_another_computer() {
    let (here, there) = (computer("Desk"), computer("Laptop"));
    let client = &here.peer().client;
    let other = ServerKey::new("laptop");
    let url = format!("ws://127.0.0.1:{}", there.program.as_ref().unwrap().port);
    client.add_server(ServerTarget::new(other.clone(), "Laptop", url));
    wait("the other computer is not connected", || {
        (client.connection(&other)?.phase == Phase::Connected).then_some(())
    });
    for (computer, server) in [(&here, &here.peer().key), (&there, &other)] {
        let project = computer.folders.path("project");
        for (account, skills) in [
            ("claudeAgent", &["for-claude"][..]),
            ("codex", &["for-codex", "for-agents"][..]),
            ("antigravity", &["for-agents"][..]),
        ] {
            let mut composer = Composer::open(client, server, account, &project);
            for skill in skills {
                composer.wait_for(skill);
            }
        }
    }

    // A skill that is put into the message as text is read from the project too.
    let project = here.folders.path("project");
    let composer = Composer::open(client, &here.peer().key, "claudeAgent", &project);
    let server = client.server(composer.server).unwrap();
    let config = server.config.as_deref().unwrap();
    let file = skill_file(config, &composer.selection, &composer.folder, "for-claude").unwrap();
    let text = skill_text(client, composer.server.clone(), &composer.folder, &file);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    assert_eq!(runtime.block_on(text).unwrap(), "Tidy the berths.");
}

#[test]
fn a_worktree_lists_its_own_skills_and_an_agent_finds_new_ones() {
    let here = computer("Desk");
    let peer = here.peer();
    let project = here.folders.path("project");
    let worktree = here.folders.path("worktree");
    let path = worktree.to_str().unwrap();
    git(
        &project,
        &["worktree", "add", "--quiet", "-b", "side", path],
    );
    put_skill(&worktree, ".agents", "of-the-branch");
    let mut composer = Composer::open(&peer.client, &peer.key, "codex", &worktree);
    composer.wait_for("of-the-branch");
    composer.wait_for("for-codex");
    let mut beside = Composer::open(&peer.client, &peer.key, "codex", &project);
    beside.wait_for("for-codex");
    assert!(
        !beside
            .lists(Marker::Skill)
            .contains(&"of-the-branch".to_owned())
    );

    let mut open = Composer::open(&peer.client, &peer.key, "claudeAgent", &project);
    open.wait_for("for-claude");
    put_skill(&project, ".claude", "written-since");
    let model = json!({ "instanceId": "claudeAgent", "model": "claude-opus-4-5" });
    peer.create_chat_with(&model);
    peer.say("Good morning");
    open.wait_for("written-since");
}
