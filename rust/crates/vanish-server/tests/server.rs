//! The real program, driven by the client the apps use.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
#[cfg(debug_assertions)]
#[path = "common/fakes.rs"]
mod fakes;
#[path = "common/peer.rs"]
mod peer;

use std::time::{Duration, Instant};

use common::Folders;
use peer::Peer;
use serde_json::{Value, json};
use vanish_client::contracts::{
    GitActionProgressEvent, GitActionProgressEventActionFailed, GitRunStackedActionResult,
    VcsStatusStreamEvent, methods as m,
};
use vanish_client::{ChatKey, FeedEvent};

#[test]
fn a_client_works_with_files_settings_and_stays_out_of_what_is_missing() {
    let folders = Folders::new();
    let project = folders.path("project");
    std::fs::write(project.join("read me.txt"), "hello").unwrap();
    std::fs::write(project.join("page.html"), "<h1>hello</h1>").unwrap();
    let cwd = project.to_str().unwrap();

    let program = folders.start();
    let peer = Peer::connect(&program);
    let config = peer.call::<m::ServerGetConfig>(json!({})).unwrap();
    let id = config["environment"]["environmentId"].clone();
    assert!(id.is_string());
    let probe = peer.call::<m::ServerProbe>(json!({})).unwrap();
    assert_eq!(probe["environmentId"], id);
    // Where chats without a project and new projects live.
    assert!(config["scratchWorkspaceRoot"].is_string(), "{config:#}");
    assert!(config["newProjectsRoot"].is_string());

    let listed = peer
        .call::<m::ProjectsListEntries>(json!({ "cwd": cwd }))
        .unwrap();
    assert_eq!(listed["entries"].as_array().unwrap().len(), 2);
    let read = peer
        .call::<m::ProjectsReadFile>(json!({ "cwd": cwd, "relativePath": "read me.txt" }))
        .unwrap();
    assert_eq!(read["contents"], "hello");

    // The address is signed, so a page without the app's header may load it.
    let resource = json!({ "_tag": "draft-workspace-file", "cwd": cwd, "path": "page.html" });
    let issued = peer
        .call::<m::AssetsCreateUrl>(json!({ "resource": resource }))
        .unwrap();
    let (status, page) = program.http("GET", issued["relativeUrl"].as_str().unwrap(), "");
    assert_eq!(status, 200);
    assert!(page.contains("<h1>hello</h1>"));
    assert_eq!(
        program.http("GET", "/api/assets/forged/page.html", "").0,
        404
    );

    peer.call::<m::ServerUpdateSettings>(json!({ "patch": { "environmentName": "Desk" } }))
        .unwrap();
    let began = Instant::now();
    while peer
        .client
        .server(&peer.key)
        .unwrap()
        .config
        .as_ref()
        .unwrap()
        .environment
        .label
        != "Desk"
    {
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "the client does not know the new name"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(peer.call::<m::WorkflowsGetDefinition>(json!({})).is_ok());

    // The tools of agents are there, also for a program of the user's without a chat's token,
    // whose message only lacks its type here. A wrong token is refused.
    let app = "x-vanish-app: agent\r\n";
    assert_eq!(program.http("POST", "/mcp", "").0, 403);
    assert_eq!(program.http("POST", "/mcp", app).0, 415);
    let forged = format!("{app}Authorization: Bearer forged\r\n");
    assert_eq!(program.http("POST", "/mcp", &forged).0, 401);

    // Only this PC may end the server, and only an app.
    assert_eq!(program.http("POST", "/api/shutdown", "").0, 403);
    let ended = program.end();
    assert!(ended < Duration::from_secs(20), "took {ended:?} to end");

    let program = folders.start();
    let peer = Peer::connect(&program);
    let config = peer.call::<m::ServerGetConfig>(json!({})).unwrap();
    assert_eq!(config["environment"]["environmentId"], id);
    assert_eq!(config["environment"]["label"], "Desk");
    program.end();
}

fn assert_only_replay(config: &Value) {
    let (replay, others): (Vec<_>, Vec<_>) = config["providers"]
        .as_array()
        .unwrap()
        .iter()
        .partition(|provider| provider["instanceId"] == "devReplay");
    assert_eq!(replay[0]["displayName"], "Replay (dev)");
    assert!(!others.is_empty());
    for other in others {
        assert_eq!(other["availability"], "unavailable");
        assert_eq!(other["installed"], false);
        assert_eq!(
            other["unavailableReason"],
            "This server only runs the replay agent."
        );
    }
}

/// Programs with the vendors' names are found here, and write down that they were started.
#[cfg(debug_assertions)]
#[test]
fn a_development_build_starts_no_vendor_program_and_no_tailscale_without_being_told() {
    let folders = Folders::new();
    let (programs, started) = (folders.path("programs"), folders.path("started"));
    std::fs::create_dir(&programs).unwrap();
    for name in ["claude", "codex", "agy", "tailscale"] {
        let (file, text) = if cfg!(windows) {
            let text = format!("@echo {name}>>\"{}\"\r\n", started.display());
            (format!("{name}.cmd"), text)
        } else {
            let text = format!("#!/bin/sh\necho {name} >> '{}'\n", started.display());
            (name.to_owned(), text)
        };
        let file = programs.join(file);
        std::fs::write(&file, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let program = folders.start_with(|command| {
        let path = std::env::join_paths(
            std::iter::once(programs.clone()).chain(std::env::split_paths(&folders.search_path())),
        );
        command
            .env("PATH", path.unwrap())
            .env_remove("VANISH_REPLAY");
    });
    let peer = Peer::connect(&program);
    assert_only_replay(&peer.call::<m::ServerGetConfig>(json!({})).unwrap());
    // Even when a person asks for it.
    let _ = peer.call::<m::ServerRefreshProviders>(json!({}));
    assert_only_replay(&peer.call::<m::ServerGetConfig>(json!({})).unwrap());
    program.end();
    assert!(
        !started.exists(),
        "{}",
        std::fs::read_to_string(&started).unwrap()
    );
}

/// What a client is told about an account over the server's own connection. The sign-ins and
/// installations themselves are tested in vanish-providers, with fakes of the programs.
#[test]
fn the_methods_of_accounts_answer() {
    let folders = Folders::new();
    let program = folders.start();
    let peer = Peer::connect(&program);
    let refreshed = peer
        .call::<m::ServerRefreshProviders>(json!({ "instanceId": "devReplay" }))
        .unwrap();
    let replay = |answer: &Value| {
        let mut providers = answer["providers"].as_array().unwrap().iter();
        providers
            .find(|provider| provider["instanceId"] == "devReplay")
            .cloned()
            .unwrap()
    };
    assert_eq!(replay(&refreshed)["status"], "ready");
    let cwd = folders.path("project");
    let modes = json!({ "instanceId": "devReplay", "cwd": cwd.to_str().unwrap() });
    peer.call::<m::ServerGetProviderRuntimeModeLimits>(modes)
        .unwrap();

    // Nobody signs in to the replay agent, and the others are not there.
    for instance in ["devReplay", "codex"] {
        let account = json!({ "instanceId": instance });
        let start = json!({ "instanceId": instance, "methodId": "chatgpt" });
        let refused = [
            peer.call::<m::ProviderAuthStart>(start).unwrap_err(),
            peer.call::<m::ProviderAuthLogout>(account.clone())
                .unwrap_err(),
            peer.call::<m::ProviderInstallStart>(account.clone())
                .unwrap_err(),
            peer.call::<m::ProviderConsumeResetCredit>(account)
                .unwrap_err(),
        ];
        println!("{instance}: {refused:#?}");
        assert!(
            refused
                .iter()
                .all(|error| !format!("{error:?}").contains("not available"))
        );
    }

    // The user's MCP servers: none yet, and none of an agent that is not there.
    let servers = peer.call::<m::McpGatewayServers>(json!({})).unwrap();
    assert_eq!(servers, json!({ "enabled": false, "servers": [] }));
    let icons = peer.call::<m::McpServerIcons>(json!({})).unwrap();
    assert_eq!(icons, json!({ "icons": {} }));
    let of_agents = peer.call::<m::ToolsAgentMcpServers>(json!({})).unwrap();
    assert_eq!(of_agents["servers"], json!([]));
    let nobody = json!({ "server": "nobody" });
    let ended = json!({ "server": "nobody", "callbackUrl": "http://127.0.0.1/?code=1" });
    let chat = json!({ "threadId": "none", "providerThreadId": "none", "server": "nobody" });
    let mut chat_ended = chat.clone();
    chat_ended["callbackUrl"] = ended["callbackUrl"].clone();
    for refused in [
        peer.call::<m::McpGatewaySignInStart>(nobody).unwrap_err(),
        peer.call::<m::McpGatewaySignInComplete>(ended).unwrap_err(),
        peer.call::<m::ProviderMcpSignInStart>(chat).unwrap_err(),
        peer.call::<m::ProviderMcpSignInComplete>(chat_ended)
            .unwrap_err(),
    ] {
        let refused = format!("{refused:?}");
        assert!(refused.contains("ProviderMcpSignInError"), "{refused}");
    }

    // Clients hear of a change of the settings by themselves.
    let instances = json!({ "devReplay": { "driver": "devReplay", "displayName": "Rehearsal" } });
    peer.call::<m::ServerUpdateSettings>(json!({ "patch": { "providerInstances": instances } }))
        .unwrap();
    let began = Instant::now();
    let shown = || {
        let server = peer.client.server(&peer.key)?;
        let config = serde_json::to_value(server.config.as_deref()?).unwrap();
        Some(replay(&config)["displayName"] == "Rehearsal")
    };
    while shown() != Some(true) {
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "the new name does not arrive"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    program.end();
}

#[test]
fn a_message_becomes_a_turn_with_an_answer() {
    let folders = Folders::new();
    let project = folders.path("project");
    let program = folders.start();
    let peer = Peer::connect(&program);
    let config = peer.call::<m::ServerGetConfig>(json!({})).unwrap();
    assert_only_replay(&config);

    peer.create_project(&project);
    let key = peer.create_chat("reply");
    peer.client.open_chat(key.clone());
    peer.say("Good morning");
    assert_eq!(peer.wait_for_answer(&key), "You wrote: Good morning");
    program.end();
}

/// An agent's edits change files nobody asked about: whoever watches the folder hears of them
/// when the turn is over.
#[test]
fn the_end_of_a_turn_tells_who_watches_the_status() {
    let folders = Folders::new();
    let project = folders.path("project");
    git(&project, &["init", "-q", "-b", "main"]);
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&project);
    let key = peer.create_chat("command-output");
    peer.client.open_chat(key.clone());

    let watcher = Peer::connect(&program);
    let mut status = watcher.client.watch::<m::SubscribeVcsStatus>(
        watcher.key.clone(),
        &serde_json::from_value(json!({ "cwd": project.to_str().unwrap() })).unwrap(),
    );
    let mut changed = move |wanted: bool| {
        let began = Instant::now();
        loop {
            assert!(began.elapsed() < Duration::from_secs(60), "never {wanted}");
            let local = match status.try_next() {
                Some(FeedEvent::Value(VcsStatusStreamEvent::Snapshot(event))) => event.local,
                Some(FeedEvent::Value(VcsStatusStreamEvent::LocalUpdated(event))) => event.local,
                Some(_) => continue,
                None => {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
            };
            if local.has_working_tree_changes == wanted {
                return;
            }
        }
    };
    changed(false);
    std::fs::write(project.join("new.txt"), "one\n").unwrap();
    peer.say("Good morning");
    peer.wait_for_answer(&key);
    changed(true);
    program.end();
}

fn git(folder: &std::path::Path, arguments: &[&str]) -> String {
    let who = [
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
    ];
    let done = std::process::Command::new("git")
        .current_dir(folder)
        .args(who)
        .args(arguments)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
    String::from_utf8(done.stdout).unwrap().trim().to_owned()
}

#[test]
fn a_chat_starts_in_a_worktree_of_its_own() {
    let folders = Folders::new();
    let project = folders.path("project");
    git(&project, &["init", "-q", "-b", "main"]);
    std::fs::write(project.join("read me.txt"), "hello").unwrap();
    std::fs::write(project.join(".gitignore"), "*.env").unwrap();
    std::fs::write(project.join(".worktreeinclude"), "local.env").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-q", "-m", "first"]);
    std::fs::write(project.join("local.env"), "KEY=1").unwrap();
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&project);

    let launch = |command: &str, strategy: Value| {
        json!({
            "commandId": command,
            "threadId": "thread-one",
            "projectId": "project-one",
            "title": "A chat",
            "modelSelection": { "instanceId": "devReplay", "model": "command-output" },
            "runtimeMode": "full-access",
            "interactionMode": "default",
            "workspaceStrategy": strategy,
            "initialMessage": { "text": "Good morning", "attachments": [] },
        })
    };
    let worktree = |base: &str| json!({ "type": "worktree", "baseRef": base });
    let why = peer
        .call::<m::LaunchThread>(launch("command:bad", worktree("nowhere")))
        .unwrap_err()
        .to_string();
    assert!(why.contains("nowhere"), "{why}");

    let input = launch("command:launch", worktree("main"));
    let launched = peer.call::<m::LaunchThread>(input.clone()).unwrap();
    assert_eq!(launched["threadId"], "thread-one");
    assert_eq!(launched["resumed"], false);
    let key = ChatKey::new(peer.key.clone(), "thread-one");
    peer.client.open_chat(key.clone());
    peer.wait_for_answer(&key);

    let folder = peer
        .call::<m::GetThreadProjection>(json!({ "threadId": "thread-one" }))
        .unwrap()["thread"]["worktreePath"]
        .as_str()
        .unwrap()
        .to_owned();
    let folder = std::path::Path::new(&folder);
    assert_eq!(
        std::fs::read_to_string(folder.join("read me.txt")).unwrap(),
        "hello"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("local.env")).unwrap(),
        "KEY=1"
    );
    assert_ne!(git(folder, &["branch", "--show-current"]), "main");
    assert_eq!(git(&project, &["branch", "--show-current"]), "main");

    // The same command again starts nothing.
    let again = peer.call::<m::LaunchThread>(input).unwrap();
    assert_eq!(again["resumed"], true);
    assert_eq!(again["projection"]["runs"].as_array().unwrap().len(), 1);
    // Another one cannot take the same chat.
    let taken = peer.call::<m::LaunchThread>(launch("command:other", json!({ "type": "root" })));
    assert!(taken.is_err());

    let lost = || {
        let at = json!({ "worktreePath": folder });
        peer.call::<m::WorkspaceWorktreeLosses>(at).unwrap()["losses"].clone()
    };
    assert_eq!(lost(), json!([]));
    let draft = folder.join("draft.txt");
    std::fs::write(&draft, "mine").unwrap();
    let name = folder.file_name().unwrap().to_str().unwrap();
    assert_eq!(
        lost(),
        json!([{ "name": name, "reason": "has uncommitted changes (1 file)" }])
    );
    std::fs::remove_file(draft).unwrap();

    // With the chat goes its folder, at once and not at the next hourly clean-up.
    let on_delete = json!({ "patch": { "storageCleanup": { "worktreeOnDelete": true } } });
    peer.call::<m::ServerUpdateSettings>(on_delete).unwrap();
    assert!(folder.exists());
    peer.call::<m::DispatchCommand>(json!({
        "type": "thread.delete", "commandId": "command:delete", "threadId": "thread-one",
    }))
    .unwrap();
    let began = Instant::now();
    while folder.exists() {
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "the worktree stays"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    program.end();
}

/// Nobody has its status open, so this is the work of the server's clock.
#[test]
fn projects_are_pulled_when_the_user_wants_it() {
    let folders = Folders::new();
    let (origin, project) = (folders.path("origin"), folders.path("project"));
    std::fs::create_dir(&origin).unwrap();
    git(&origin, &["init", "-q", "-b", "main"]);
    git(&origin, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git(folders.root.path(), &["clone", "-q", "origin", "project"]);
    git(&origin, &["commit", "-q", "--allow-empty", "-m", "second"]);
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&project);
    let set = |patch: Value| {
        peer.call::<m::ServerUpdateSettings>(json!({ "patch": patch }))
            .unwrap();
    };
    let subject = || git(&project, &["log", "-1", "--format=%s"]);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(subject(), "first", "nobody asked for it");
    set(json!({ "defaultAutoPull": true }));
    let began = Instant::now();
    while subject() != "second" {
        let log = || std::fs::read_to_string(folders.path("data/userdata/logs/server.log"));
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "not pulled: {:?}",
            log()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    program.end();
}

/// Runs a commit or a push as the app does, to its end.
fn run_git_action(
    peer: &Peer,
    input: Value,
) -> Result<GitRunStackedActionResult, GitActionProgressEventActionFailed> {
    let input = serde_json::from_value(input).unwrap();
    let mut feed = peer
        .client
        .perform::<m::GitRunStackedAction>(peer.key.clone(), &input);
    let began = Instant::now();
    loop {
        match feed.try_next() {
            Some(FeedEvent::Value(GitActionProgressEvent::ActionFinished(done))) => {
                return Ok(done.result);
            }
            Some(FeedEvent::Value(GitActionProgressEvent::ActionFailed(failed))) => {
                return Err(failed);
            }
            Some(FeedEvent::Failed(error)) => panic!("{error}"),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(20)),
        }
        assert!(began.elapsed() < Duration::from_secs(180), "no end");
    }
}

#[test]
fn the_git_panel_pushes_to_the_primary_and_can_keep_a_mirror_only_tip() {
    let folders = Folders::new();
    let project = folders.path("project");
    let run = |args: &[&str]| git(&project, args);
    run(&["init", "-q", "-b", "main"]);
    run(&["commit", "-q", "--allow-empty", "-m", "shared"]);
    let first = run(&["rev-parse", "HEAD"]);
    for remote in ["primary", "origin"] {
        git(folders.root.path(), &["init", "-q", "--bare", remote]);
        run(&["remote", "add", remote, &format!("../{remote}")]);
        run(&["push", "-q", "-u", remote, "main"]);
    }
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&project);
    let config = peer.call::<m::ServerGetConfig>(json!({})).unwrap();
    assert_eq!(config["environment"]["capabilities"]["gitHomes"], true);
    let here = || json!({"cwd":project});
    let read = || peer.call::<m::GitReadHomes>(here()).unwrap();
    let compare = || peer.call::<m::GitCompareMirror>(here()).unwrap();
    assert_eq!(read()["primary"], "origin");
    let choose = |mirror: &str| {
        peer.call::<m::GitSetHomes>(json!({
            "cwd":project, "primary":"primary", "mirror":mirror,
        }))
    };
    assert!(choose("primary").is_err());
    choose("origin").unwrap();
    let shown = read();
    assert_eq!(shown["chosenPrimary"], "primary");
    assert_eq!(shown["gitPushRemote"], "origin", "{shown}");
    assert_eq!(shown["mirror"], "origin");
    assert_eq!(compare()["state"], "in-sync");

    run(&["commit", "-q", "--allow-empty", "-m", "new"]);
    let second = run(&["rev-parse", "HEAD"]);
    run_git_action(
        &peer,
        json!({"actionId":"push", "cwd":project, "action":"push", "expectedBranch":"main"}),
    )
    .unwrap();
    let remote_main = |remote: &str| git(&folders.path(remote), &["rev-parse", "refs/heads/main"]);
    assert_eq!(remote_main("primary"), second);
    assert_eq!(remote_main("origin"), first);
    let comparison = compare();
    assert_eq!(comparison["state"], "behind", "{comparison}");
    assert!(comparison["graceMs"].as_u64().unwrap() > 0);
    run(&["push", "-q", "origin", "HEAD:refs/heads/only"]);
    assert_eq!(compare()["state"], "own");
    let keep = || {
        peer.call::<m::GitRescueMirror>(json!({
            "cwd":project, "mirror":"origin", "branch":"only", "oid":second, "local":"saved/only",
        }))
    };
    keep().unwrap();
    assert_eq!(run(&["rev-parse", "saved/only"]), second);
    assert_eq!(run(&["branch", "--show-current"]), "main");
    assert!(keep().is_err(), "never overwrite the first rescue");
    peer.call::<m::GitSetHomes>(json!({"cwd":project, "primary":null, "mirror":null}))
        .unwrap();
    assert!(read()["chosenPrimary"].is_null());
    assert!(peer.call::<m::GitCompareMirror>(here()).is_err());
    program.end();
}

#[test]
fn a_new_large_file_address_requires_consent_before_even_a_local_commit() {
    let folders = Folders::new();
    let project = folders.path("project");
    let run = |args: &[&str]| git(&project, args);
    run(&["init", "-q", "-b", "main"]);
    git(folders.root.path(), &["init", "-q", "--bare", "origin"]);
    run(&["remote", "add", "origin", "../origin"]);
    std::fs::write(
        project.join(".lfsconfig"),
        "[lfs]\nurl = https://local:example-secret@assets.invalid/objects?token=example-secret\n",
    )
    .unwrap();
    run(&["add", ".lfsconfig"]);
    run(&["commit", "-q", "-m", "LFS address"]);
    let before = run(&["rev-parse", "HEAD"]);
    std::fs::write(project.join("work.txt"), "keep this").unwrap();
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&project);
    let review = peer
        .call::<m::GitReviewPush>(json!({"cwd":project}))
        .unwrap();
    assert_eq!(review["address"], "https://assets.invalid/objects");
    assert!(review["confirmation"].is_string());
    let panel = peer
        .call::<m::GitReadHomes>(json!({"cwd":project}))
        .unwrap();
    assert!(!panel.to_string().contains("example-secret"));
    assert_eq!(panel["largeFiles"]["upload"], review);
    let upload = review["confirmation"].clone();
    assert!(
        peer.call::<m::GitDownloadLargeFiles>(json!({"cwd":project, "confirmation":upload}))
            .is_err(),
        "an upload is not a download"
    );
    let failed = run_git_action(
        &peer,
        json!({
            "actionId":"not-approved", "cwd":project, "action":"commit_push", "commitMessage":"new",
        }),
    )
    .unwrap_err();
    assert!(
        failed.message.contains("confirm the Git LFS address"),
        "{failed:?}"
    );
    assert_eq!(run(&["rev-parse", "HEAD"]), before);
    assert_eq!(run(&["status", "--porcelain"]), "?? work.txt");
    program.end();
}

#[test]
fn a_push_that_cannot_be_compared_with_its_upstream_fails() {
    let folders = Folders::new();
    let project = folders.path("project");
    git(folders.root.path(), &["init", "-q", "--bare", "origin"]);
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.name", "Test"]);
    git(&project, &["config", "user.email", "test@example.invalid"]);
    git(&project, &["remote", "add", "origin", "../origin"]);
    for subject in ["first", "second", "third"] {
        git(&project, &["commit", "-q", "--allow-empty", "-m", subject]);
    }
    git(&project, &["push", "-q", "-u", "origin", "main"]);
    let second = git(&project, &["rev-parse", "HEAD~1"]);
    git(&project, &["reset", "-q", "--hard", "HEAD~2"]);
    // Once the commit is made, Git cannot walk the upstream's history, nor fetch it again.
    std::fs::rename(folders.path("origin"), folders.path("away")).unwrap();
    let (folder, name) = second.split_at(2);
    let hook = project.join(".git/hooks/post-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let script = format!("#!/bin/sh\nmv .git/objects/{folder}/{name} ../object\n");
    std::fs::write(&hook, script).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(project.join("new.txt"), "hello").unwrap();

    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&project);
    let push = json!({
        "actionId": "action-one",
        "cwd": project,
        "action": "commit_push",
        "commitMessage": "mine",
    });
    let failed = run_git_action(&peer, push).unwrap_err();
    assert!(folders.path("object").exists(), "{failed:?}");
    assert!(
        failed
            .message
            .contains("Could not compare main with origin/main."),
        "{failed:?}"
    );
    program.end();
}

/// The user's own program writes the title, the branch name and the commit message, each with one
/// start.
#[cfg(debug_assertions)]
#[test]
fn short_texts_come_from_the_users_program() {
    let folders = Folders::new();
    let (project, log) = (folders.path("project"), folders.path("log"));
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["config", "user.name", "Test"]);
    git(&project, &["config", "user.email", "test@example.invalid"]);
    git(&project, &["commit", "-q", "--allow-empty", "-m", "first"]);
    fakes::install_vendors(folders.root.path(), &log);
    let program = folders.start_with(|command| {
        command
            .env_remove("VANISH_REPLAY")
            .env("VANISH_FAKE_PROGRAMS", folders.root.path());
    });
    let peer = Peer::connect(&program);
    peer.create_project(&project);
    peer.call::<m::LaunchThread>(json!({
        "commandId": "command:launch",
        "threadId": "thread-one",
        "projectId": "project-one",
        "title": "Good morning",
        "generateTitle": true,
        "modelSelection": { "instanceId": "codex", "model": "gpt-test" },
        "runtimeMode": "full-access",
        "interactionMode": "default",
        "workspaceStrategy": { "type": "worktree", "baseRef": "main" },
        "initialMessage": { "text": "Good morning", "attachments": [] },
    }))
    .unwrap();

    let began = Instant::now();
    let folder = loop {
        let chat = peer.call::<m::GetThreadProjection>(json!({ "threadId": "thread-one" }));
        let thread = chat.unwrap()["thread"].clone();
        let named = thread["branch"]
            .as_str()
            .is_some_and(|name| name.ends_with("/fake-branch"));
        if named && thread["title"] == "Fake title" {
            break thread["worktreePath"].as_str().unwrap().to_owned();
        }
        let patient = began.elapsed() < Duration::from_secs(180);
        assert!(
            patient,
            "{thread:#}\n{}",
            std::fs::read_to_string(&log).unwrap()
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let folder = std::path::Path::new(&folder);
    assert!(git(folder, &["branch", "--show-current"]).ends_with("/fake-branch"));

    std::fs::write(folder.join("new.txt"), "hello").unwrap();
    let commit = json!({
        "actionId": "action-one",
        "cwd": folder,
        "action": "commit",
        "threadId": "thread-one",
    });
    run_git_action(&peer, commit).unwrap();
    assert_eq!(
        git(folder, &["log", "-1", "--format=%s%n%n%b"]),
        "Fake subject\n\nFake body"
    );
    program.end();

    let log = std::fs::read_to_string(&log).unwrap();
    let mut asked: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["fields"].take())
        .filter(|fields| !fields.is_null())
        .collect();
    asked.sort_by_key(Value::to_string);
    let title = json!(["title", "needsRefinement"]);
    assert_eq!(
        asked,
        [json!(["branch"]), json!(["subject", "body"]), title],
        "{log}"
    );
}

/// The list comes at once; which repository a project belongs to is asked beside it and told after.
#[test]
fn a_started_server_finds_the_repository_of_a_project() {
    let folders = Folders::new();
    let project = folders.path("project");
    git(&project, &["init", "-q", "-b", "main"]);
    git(
        &project,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/one.git",
        ],
    );
    let program = folders.start();
    Peer::connect(&program).create_project(&project);
    program.end();

    let program = folders.start();
    let peer = Peer::connect(&program);
    let began = Instant::now();
    let found = || {
        let server = peer.client.server(&peer.key)?;
        let identity = server
            .chats
            .projects
            .values()
            .next()?
            .repository_identity
            .clone();
        identity
            .flatten()
            .map(|identity| identity.canonical_key.to_string())
    };
    loop {
        if let Some(key) = found() {
            assert_eq!(key, "github.com/example/one");
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "no repository");
        std::thread::sleep(Duration::from_millis(20));
    }
    program.end();
}

#[test]
fn a_damaged_settings_file_is_told_until_it_is_repaired() {
    let folders = Folders::new();
    let state = folders.path("data").join("userdata");
    std::fs::create_dir_all(&state).unwrap();
    let file = state.join("settings.json");
    std::fs::write(&file, "{ broken").unwrap();
    let program = folders.start();
    let peer = Peer::connect(&program);
    let wait_until = |damaged: bool| {
        let began = Instant::now();
        loop {
            let server = peer.client.server(&peer.key);
            if let Some(config) = server.and_then(|server| server.config.clone())
                && config.settings_file_failure.is_some() == damaged
            {
                break config;
            }
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "damaged: {damaged}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let told = wait_until(true).settings_file_failure.clone().unwrap();
    assert_eq!(told.path, file.to_string_lossy());
    let patch = json!({ "patch": { "environmentName": "Desk" } });
    assert!(peer.call::<m::ServerUpdateSettings>(patch).is_err());
    std::fs::write(&file, "{}").unwrap();
    wait_until(false);
    program.end();
}

#[test]
fn a_data_folder_has_one_server() {
    let folders = Folders::new();
    let program = folders.start();
    let data = folders.path("data");
    let second = folders
        .command(&["serve", "--port", "0", "--base-dir", data.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!second.status.success());
    program.end();
}

/// `cargo test --release -- --ignored measure --nocapture`
#[test]
#[ignore = "measures"]
fn measure() {
    let folders = Folders::new();
    folders.start().end();
    let program = folders.start();
    println!("ready after {:?}", program.started_in);
    println!("process {}", program.child.id());
    std::thread::sleep(Duration::from_secs(60));
    println!("ended after {:?}", program.end());
}

/// A chat made the ordinary way keeps the id Codex gave its thread, so that the first message after
/// a restart resumes it.
#[cfg(debug_assertions)]
#[test]
fn a_codex_chat_is_resumed_after_a_restart() {
    let folders = Folders::new();
    let (project, log) = (folders.path("project"), folders.path("log"));
    fakes::install_vendors(folders.root.path(), &log);
    let start = || {
        folders.start_with(|command| {
            command
                .env_remove("VANISH_REPLAY")
                .env("VANISH_FAKE_PROGRAMS", folders.root.path());
        })
    };
    // The chat's provider threads and finished answers, once there are `count` of the latter.
    let answered = |peer: &Peer, count: usize| {
        let began = Instant::now();
        loop {
            let chat = peer.call::<m::GetThreadProjection>(json!({ "threadId": "thread-one" }));
            let chat = chat.unwrap();
            let runs = chat["runs"].as_array().unwrap();
            if runs.len() == count && runs.iter().all(|run| run["status"] == "completed") {
                return chat["providerThreads"].clone();
            }
            let patient = began.elapsed() < Duration::from_secs(120);
            assert!(
                patient,
                "{chat:#}\n{}",
                std::fs::read_to_string(&log).unwrap()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    let program = start();
    let peer = Peer::connect(&program);
    peer.create_project(&project);
    peer.create_chat_with(&json!({ "instanceId": "codex", "model": "gpt-test" }));
    peer.say("Hello");
    let first = answered(&peer, 1);
    let native = first[0]["nativeThreadRef"]["nativeId"].clone();
    assert!(native.is_string(), "{first:#}");
    program.end();

    let program = start();
    let peer = Peer::connect(&program);
    peer.call::<m::DispatchCommand>(json!({
        "type": "message.dispatch",
        "commandId": "command:again",
        "createdBy": "user",
        "creationSource": "web",
        "threadId": "thread-one",
        "messageId": "message-two",
        "text": "Hello again",
        "attachments": [],
        "dispatchMode": { "type": "start_immediately" },
    }))
    .unwrap();
    let second = answered(&peer, 2);
    program.end();

    assert_eq!(second.as_array().unwrap().len(), 1, "{second:#}");
    assert_eq!(second[0]["nativeThreadRef"]["nativeId"], native);
    let log = std::fs::read_to_string(&log).unwrap();
    let opened: Vec<(Value, Value)> = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|entry| {
            entry["method"]
                .as_str()
                .is_some_and(|name| name.starts_with("thread/"))
        })
        .map(|entry| (entry["method"].clone(), entry["session"].clone()))
        .collect();
    let started = (json!("thread/start"), Value::Null);
    assert_eq!(opened, [started, (json!("thread/resume"), native)], "{log}");
}
