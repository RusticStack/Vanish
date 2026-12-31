//! Moving over from Orca with the real program: an invented Orca folder, and fakes of the vendors'
//! programs that write down which conversation they were asked to go on with.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/fakes.rs"]
mod fakes;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{Folders, Program};
use fakes::{install, install_vendors};
use peer::Peer;
use serde_json::{Value, json};
use vanish_client::ChatKey;
use vanish_client::FeedEvent;
use vanish_client::contracts::{OrcaChoices, OrcaImportProgress, Rpc, methods as m};
use vanish_db::rusqlite::Connection;

const CLAUDE: &str = "11111111-1111-4111-8111-111111111111";
const OPEN: &str = "22222222-2222-4222-8222-222222222222";
const CODEX: &str = "33333333-3333-4333-8333-333333333333";
const AGY: &str = "44444444-4444-4444-8444-444444444444";
/// The programs are slow to start on a busy machine.
const PATIENCE: Duration = Duration::from_secs(180);

fn put(path: &Path, records: &[Value]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let lines: String = records.iter().map(|record| format!("{record}\n")).collect();
    std::fs::write(path, lines).unwrap();
}

fn database(path: &Path, sql: &str) -> Connection {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let connection = Connection::open(path).unwrap();
    connection.execute_batch(sql).unwrap();
    connection
}

fn git(folder: &Path, arguments: &[&str]) {
    let who = [
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
    ];
    let done = Command::new("git")
        .current_dir(folder)
        .args(who)
        .args(arguments)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

/// A folder link that needs no privilege: a junction on Windows.
fn link(at: &Path, target: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        let line = format!("/c mklink /J \"{}\" \"{}\"", at.display(), target.display());
        let made = Command::new("cmd").raw_arg(line).output().unwrap();
        assert!(made.status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
}

/// Every file and folder below.
fn all(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(all(&path));
        }
        found.push(path);
    }
    found.sort();
    found
}

/// A PC with Orca: one project with a worktree, an account of its own for Claude, and four chats.
struct Pc {
    folders: Folders,
    /// The home folder and the programs of whoever runs the test.
    owner: tempfile::TempDir,
    log: PathBuf,
    project: PathBuf,
    worktree: PathBuf,
    account: PathBuf,
}

impl Pc {
    fn new() -> Self {
        let folders = Folders::new();
        let (home, project) = (folders.path("home"), folders.path("project"));
        let worktree = folders.path("feature");
        git(&project, &["init", "-q", "-b", "main"]);
        git(&project, &["commit", "-q", "--allow-empty", "-m", "Start"]);
        git(
            &project,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feature",
                worktree.to_str().unwrap(),
            ],
        );

        let orca = home.join(if cfg!(windows) {
            "AppData/Roaming/orca"
        } else {
            ".config/orca"
        });
        let account = orca.join("claude-profiles/a1/home");
        put(
            &orca.join("orca-profile-index.json"),
            &[json!({ "activeProfileId": "local-default" })],
        );
        let profile = database(
            &orca.join("profiles/local-default/profile-state.db"),
            "CREATE TABLE profile_state_documents(domain TEXT PRIMARY KEY, payload TEXT, revision INTEGER);
             CREATE TABLE profile_state_document_parts_meta(domain TEXT PRIMARY KEY, legacy_revision INTEGER);
             CREATE TABLE profile_state_document_parts(domain TEXT, part_key TEXT, payload TEXT, ordinal INTEGER);",
        );
        for (domain, payload) in [
            (
                "repos",
                json!([{ "id": "r1", "path": project, "displayName": "Moved", "kind": "git" }]),
            ),
            (
                "settings",
                json!({ "claudeManagedAccounts": [
                { "id": "a1", "email": "one@example.invalid", "managedAuthRuntime": "host" },
            ] }),
            ),
        ] {
            let row = (domain, payload.to_string());
            profile
                .execute(
                    "INSERT INTO profile_state_documents VALUES (?1, ?2, 7)",
                    row,
                )
                .unwrap();
        }
        let bound = json!({
            "providerHandleChain": [{ "handle": { "sessionId": CLAUDE } }],
            "accountHome": { "variable": "CLAUDE_CONFIG_DIR", "path": account },
        });
        database(
            &orca.join("agent-session-domain.db"),
            "CREATE TABLE agent_session_records(session_id TEXT, record_json TEXT);",
        )
        .execute(
            "INSERT INTO agent_session_records VALUES ('one', ?1)",
            [bound.to_string()],
        )
        .unwrap();

        for (id, request) in [(CLAUDE, "Ask Claude"), (OPEN, "Still open")] {
            put(
                &home.join(format!(".claude/projects/demo/{id}.jsonl")),
                &[
                    json!({ "type": "user", "sessionId": id, "cwd": project,
                    "timestamp": "2026-01-02T03:04:05.000Z", "message": { "content": request } }),
                    json!({ "type": "assistant", "sessionId": id, "timestamp": "2026-01-02T03:04:06.000Z",
                    "message": { "model": "claude-test", "content": "Sure" } }),
                ],
            );
        }
        std::fs::create_dir_all(&account).unwrap();
        link(&account.join("projects"), &home.join(".claude/projects"));
        let open = json!({ "pid": std::process::id(), "sessionId": OPEN });
        put(&home.join(".claude/sessions/1.json"), &[open]);
        put(
            &home.join(format!(
                ".codex/sessions/2026/01/02/rollout-2026-01-02T03-04-05-{CODEX}.jsonl"
            )),
            &[
                json!({ "type": "session_meta", "payload": { "id": CODEX, "cwd": worktree, "thread_source": "user" } }),
                json!({ "type": "turn_context", "payload": { "model": "gpt-5-codex", "effort": "high" } }),
                json!({ "type": "event_msg", "payload": { "type": "user_message", "message": "Ask Codex" } }),
                json!({ "type": "response_item", "payload": { "type": "message", "role": "assistant",
                "content": [{ "type": "output_text", "text": "Sure" }] } }),
            ],
        );
        let agy = home.join(".gemini/antigravity-cli");
        put(
            &agy.join(format!(
                "brain/{AGY}/.system_generated/logs/transcript.jsonl"
            )),
            &[
                json!({ "step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT",
                "content": "<USER_REQUEST>\nAsk Antigravity\n</USER_REQUEST>" }),
                json!({ "step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "content": "Sure" }),
            ],
        );
        put(&agy.join(format!("conversations/{AGY}.db")), &[]);
        let uri = format!(
            "file:///{}",
            project
                .to_str()
                .unwrap()
                .replace('\\', "/")
                .trim_start_matches('/')
        );
        database(
            &agy.join("conversation_summaries.db"),
            "CREATE TABLE conversation_summaries(conversation_id TEXT, title TEXT, workspace_uris TEXT,
                 parent_conversation_id TEXT);",
        )
        .execute(
            "INSERT INTO conversation_summaries VALUES (?1, '', ?2, '')",
            [AGY, &json!([uri]).to_string()],
        )
        .unwrap();

        codex_account(&home.join(".codex"), &json!({ "models": ["gpt-now"] }));

        let (root, log) = (folders.root.path(), folders.path("log"));
        std::fs::write(&log, "").unwrap();
        install_vendors(root, &log);

        let owner = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(owner.path().join("home/.claude/projects")).unwrap();
        for name in ["codex", "agy", "claude", "gh", "npm", "orca"] {
            let started = owner.path().join(format!("{name} was started"));
            install(
                owner.path(),
                name,
                &format!("echo > \"{}\"", started.display()),
            );
        }
        Self {
            folders,
            owner,
            log,
            project,
            worktree,
            account,
        }
    }

    /// As if whoever runs the test started Vanish in a terminal of their own Orca.
    fn start(&self) -> Program {
        self.folders.start_with(|command| {
            let (own, home) = (self.owner.path(), self.owner.path().join("home"));
            let found = self.folders.search_path();
            let path = std::iter::once(own.to_owned()).chain(std::env::split_paths(&found));
            command
                .env_remove("VANISH_REPLAY")
                .env("VANISH_FAKE_PROGRAMS", self.folders.root.path())
                .env("PATH", std::env::join_paths(path).unwrap())
                .env("ORCA_PANE_KEY", "pane");
            for name in [
                "HOME",
                "USERPROFILE",
                "APPDATA",
                "LOCALAPPDATA",
                "XDG_CONFIG_HOME",
            ] {
                command.env(name, &home);
            }
            for name in ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "VANISH_HOME"] {
                command.env(name, home.join(name));
            }
        })
    }

    /// The conversations the programs opened, oldest first.
    fn opened(&self) -> Vec<Value> {
        let log = std::fs::read_to_string(&self.log).unwrap();
        log.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

fn same_folder(shown: &Value, folder: &Path) -> bool {
    let key = |path: &str| path.replace('\\', "/").trim_end_matches('/').to_lowercase();
    shown
        .as_str()
        .is_some_and(|shown| key(shown) == key(folder.to_str().unwrap()))
}

fn import(peer: &Peer, choices: Value) -> Vec<(String, Value)> {
    import_by::<m::OrcaImport>(peer, choices)
}

/// The outcome of each item, by its key.
fn import_by<M>(peer: &Peer, choices: Value) -> Vec<(String, Value)>
where
    M: Rpc<Input = OrcaChoices, Output = OrcaImportProgress> + 'static,
{
    let choices: OrcaChoices = serde_json::from_value(choices).unwrap();
    let mut feed = peer.client.watch::<M>(peer.key.clone(), &choices);
    let (began, mut report) = (Instant::now(), Vec::new());
    loop {
        match feed.try_next() {
            Some(FeedEvent::Value(progress)) => {
                for item in &progress.items {
                    report.push((
                        item.key.clone(),
                        serde_json::to_value(&item.outcome).unwrap(),
                    ));
                }
                assert_eq!(progress.done, report.len() as u64);
                if progress.done == progress.total {
                    return report;
                }
            }
            Some(FeedEvent::Failed(error)) => panic!("{error}"),
            Some(FeedEvent::Restarted) => panic!("the import started twice"),
            None => std::thread::sleep(Duration::from_millis(10)),
        }
        assert!(
            began.elapsed() < PATIENCE,
            "the import does not end: {report:?}"
        );
    }
}

fn outcome<'a>(report: &'a [(String, Value)], key: &str) -> &'a str {
    let found = report.iter().find(|(held, _)| held == key);
    found.unwrap_or_else(|| panic!("no {key}: {report:?}")).1["type"]
        .as_str()
        .unwrap()
}

fn wait<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let began = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(began.elapsed() < PATIENCE, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The chat with this title in the list, as `(id, row)`.
fn listed(peer: &Peer, title: &str) -> Option<(String, Value)> {
    let server = peer.client.server(&peer.key)?;
    let row = server
        .chats
        .threads
        .values()
        .find(|thread| thread.title == title)?;
    let row = serde_json::to_value(&**row).unwrap();
    Some((row["id"].as_str().unwrap().to_owned(), row))
}

/// Everything said in the chat, once the program's answer is there.
fn talk(peer: &Peer, thread: &str, text: &str, program: &str) -> Vec<String> {
    let key = ChatKey::new(peer.key.clone(), thread);
    peer.client.open_chat(key.clone());
    peer.call::<m::DispatchCommand>(json!({
        "type": "message.dispatch",
        "commandId": format!("command:{thread}"),
        "createdBy": "user",
        "creationSource": "web",
        "threadId": thread,
        "messageId": format!("message:{thread}"),
        "text": text,
        "attachments": [],
        "dispatchMode": { "type": "start_immediately" },
    }))
    .unwrap();
    let mut said = Vec::new();
    let began = Instant::now();
    // Antigravity gets Vanish's instructions around the first message.
    let heard = format!("{program} heard");
    let is_answer = |said: &String| said.starts_with(&heard) && said.contains(text);
    while !said.iter().any(is_answer) {
        let chat = peer.client.chat(&key);
        assert!(began.elapsed() < PATIENCE, "no answer: {chat:#?}");
        let data = chat.and_then(|chat| chat.data.clone());
        said = data.map_or_else(Vec::new, |data| {
            data.messages
                .values()
                .map(|message| message.text.clone())
                .collect()
        });
        std::thread::sleep(Duration::from_millis(20));
    }
    peer.client.close_chat(key);
    said
}

#[test]
fn a_missing_folder_can_be_recovered_as_history_without_a_project() {
    let pc = Pc::new();
    let home = pc.folders.path("home");
    let key = "chat:claude:missing";
    let source = home.join(".claude/projects/demo/missing.jsonl");
    put(
        &source,
        &[
            json!({"type": "user", "sessionId": "missing", "cwd": home.join("gone"),
        "message": {"content": "Recovered history"}}),
        ],
    );
    let before = std::fs::read(&source).unwrap();
    let program = pc.start();
    let peer = Peer::connect(&program);
    let scan = || peer.call::<m::OrcaScan>(json!({})).unwrap()["scan"].clone();
    let found = scan();
    assert_eq!(found["recoverHistory"], true);
    assert!(
        found["chats"]
            .as_array()
            .unwrap()
            .iter()
            .any(|chat| chat["key"] == key && chat["historyOnly"].is_number())
    );
    let choices = json!({"reviewed": [key], "items": { (key): "history" }});
    let first = import(&peer, choices.clone());
    assert_eq!(first.len(), 1);
    assert_eq!(outcome(&first, key), "added", "{first:?}");
    assert_eq!(outcome(&import(&peer, choices), key), "alreadyThere");
    assert!(scan()["present"].as_array().unwrap().contains(&json!(key)));
    assert_eq!(std::fs::read(&source).unwrap(), before);
    assert!(pc.opened().iter().all(|entry| entry["session"].is_null()));
}

#[test]
fn chats_from_orca_go_on_in_their_own_programs() {
    let pc = Pc::new();
    let untouched = all(pc.owner.path());
    let program = pc.start();
    let peer = Peer::connect(&program);
    let scan = || peer.call::<m::OrcaScan>(json!({})).unwrap()["scan"].clone();

    let found = scan();
    assert_eq!(found["projects"].as_array().unwrap().len(), 1, "{found:#}");
    assert_eq!(found["chats"].as_array().unwrap().len(), 4, "{found:#}");
    let project = found["projects"][0]["key"].as_str().unwrap();
    let chat = |provider: &str, id: &str| format!("chat:{provider}:{id}");
    let own = found["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["inOrcaFolder"] == true);
    assert_eq!(own.unwrap()["key"], "account:claude:a1");

    let choices = json!({ "items": { chat("claude", OPEN): "copy" } });
    let first = import(&peer, choices.clone());
    let taken = [
        project.to_owned(),
        "account:claude:a1".to_owned(),
        chat("claude", CLAUDE),
        chat("claude", OPEN),
        chat("codex", CODEX),
        chat("antigravity", AGY),
    ];
    for key in &taken {
        assert_eq!(outcome(&first, key), "added", "{key}: {first:?}");
    }

    // Again: nothing new, nothing twice.
    let second = import(&peer, choices.clone());
    for (key, outcome) in &second {
        assert_eq!(outcome["type"], "alreadyThere", "{key}: {outcome}");
    }
    let present = scan()["present"].clone();
    for key in &taken {
        assert!(
            present.as_array().unwrap().contains(&json!(key)),
            "{key}: {present}"
        );
    }
    let settings = peer.call::<m::ServerGetConfig>(json!({})).unwrap()["settings"].clone();
    assert_eq!(
        settings["providerInstances"].as_object().unwrap().len(),
        2,
        "{settings:#}"
    );

    // They are in the list, settled, and each goes on where it was.
    let start = |title: &str| wait(title, || listed(&peer, title));
    for (title, session, method, name, folder) in [
        ("Ask Claude", CLAUDE, "resume", "claude", &pc.project),
        ("Still open", OPEN, "fork", "claude", &pc.project),
        ("Ask Codex", CODEX, "thread/resume", "codex", &pc.worktree),
        ("Ask Antigravity", AGY, "session/resume", "agy", &pc.project),
    ] {
        let (id, row) = start(title);
        assert_eq!(row["settledOverride"], "settled", "{row:#}");
        // The account no longer offers the model it ran on: it goes on with the usual one.
        assert_ne!(row["modelSelection"]["model"], "gpt-5-codex", "{row:#}");
        let said = talk(&peer, &id, "Carry on, please", name);
        assert!(said.iter().any(|text| text == title), "{said:?}");
        assert!(said.iter().any(|text| text == "Sure"), "{said:?}");
        let opened = pc.opened();
        let [entry] = opened
            .iter()
            .filter(|entry| entry["program"] == name && entry["session"] == session)
            .collect::<Vec<_>>()[..]
        else {
            panic!("{title}: {opened:#?}");
        };
        assert_eq!(entry["method"], method, "{entry:#}");
        assert!(same_folder(&entry["folder"], folder), "{entry:#}");
        assert_eq!(entry["orca"], json!([]), "{entry:#}");
        // Antigravity may get a folder of its own; none is the owner's.
        let profile = Path::new(entry["profile"].as_str().unwrap());
        assert!(profile.starts_with(pc.folders.root.path()), "{entry:#}");
        match (title, name) {
            ("Ask Claude", _) => assert!(same_folder(&entry["home"], &pc.account), "{entry:#}"),
            (_, "agy") => {
                let gemini = pc.folders.path("home").join(".gemini");
                let line = entry["argv"].as_array().unwrap();
                assert!(
                    line.iter().any(|argument| same_folder(argument, &gemini)),
                    "{entry:#}"
                );
                assert!(line.contains(&json!("antigravity-cli")), "{entry:#}");
            }
            // The program's own default folder: its variable is not set.
            _ => assert_eq!(entry["home"], Value::Null, "{entry:#}"),
        }
    }
    let resumed = |entry: &&Value| !entry["session"].is_null();
    assert_eq!(
        pc.opened().iter().filter(resumed).count(),
        4,
        "{:#?}",
        pc.opened()
    );

    // What ran here is left alone; what was deleted here stays away until it is asked for.
    let (id, _) = start("Ask Antigravity");
    peer.call::<m::DispatchCommand>(
        json!({ "type": "thread.delete", "commandId": "command:delete", "threadId": id }),
    )
    .unwrap();
    wait("deleted", || {
        listed(&peer, "Ask Antigravity").is_none().then_some(())
    });
    let gone = chat("antigravity", AGY);
    assert_eq!(scan()["removed"], json!([gone]));
    let third = import(&peer, choices);
    assert_eq!(outcome(&third, &gone), "skipped");
    assert!(
        third.iter().all(|(_, outcome)| outcome["type"] != "added"),
        "{third:?}"
    );
    let fourth = import(&peer, json!({ "items": { gone.clone(): "take" } }));
    assert_eq!(outcome(&fourth, &gone), "added");
    let (again, _) = start("Ask Antigravity");
    assert_ne!(again, id);

    assert!(pc.account.join("projects").exists());
    program.end();
    // PowerShell keeps a cache of its own there.
    let cache = pc.owner.path().join("home/Microsoft");
    let mut now = all(pc.owner.path());
    now.retain(|path| !path.starts_with(&cache));
    assert_eq!(now, untouched);
}

#[test]
fn an_account_that_works_in_the_folder_anyway_is_not_added_again() {
    let pc = Pc::new();
    let program = pc.start();
    let peer = Peer::connect(&program);
    // The one by a variable, the other because the computer has a sign-in there.
    let variable = json!({ "name": "CLAUDE_CONFIG_DIR", "value": pc.account });
    let instances = json!({
        "claudeAgent": { "driver": "claudeAgent", "environment": [variable] },
        "antigravity": { "driver": "antigravity", "enabled": true },
    });
    let patch = json!({ "patch": { "providerInstances": instances } });
    peer.call::<m::ServerUpdateSettings>(patch).unwrap();

    let report = import(&peer, json!({}));
    assert_eq!(outcome(&report, "account:claude:a1"), "alreadyThere");
    let settings = peer.call::<m::ServerGetConfig>(json!({})).unwrap()["settings"].clone();
    let held = settings["providerInstances"].as_object().unwrap();
    assert_eq!(held.len(), 2, "{settings:#}");
    let (_, row) = wait("Ask Antigravity", || listed(&peer, "Ask Antigravity"));
    assert_eq!(
        row["modelSelection"]["instanceId"], "antigravity",
        "{row:#}"
    );
    program.end();
}

/// Tells the fake of Codex about the account in this folder.
fn codex_account(folder: &Path, account: &Value) {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(folder.join("fake.json"), account.to_string()).unwrap();
}

#[test]
fn a_chat_keeps_its_model_only_when_its_own_account_has_it() {
    let pc = Pc::new();
    let other = pc.folders.path("other-codex");
    codex_account(&other, &json!({ "models": ["gpt-now", "gpt-5-codex"] }));
    let program = pc.start();
    let peer = Peer::connect(&program);
    let instances = json!({
        "codex": { "driver": "codex" },
        "other": { "driver": "codex", "config": { "homePath": other } },
    });
    let patch = json!({ "patch": { "providerInstances": instances } });
    peer.call::<m::ServerUpdateSettings>(patch).unwrap();
    wait("the other account has no models", || {
        let config = peer.call::<m::ServerGetConfig>(json!({})).unwrap();
        let mut accounts = config["providers"].as_array().unwrap().iter();
        let account = accounts.find(|account| account["instanceId"] == "other")?;
        (account["models"].as_array()?.len() == 2).then_some(())
    });

    let report = import(&peer, json!({}));
    assert_eq!(
        outcome(&report, &format!("chat:codex:{CODEX}")),
        "added",
        "{report:?}"
    );
    let (_, row) = wait("Ask Codex", || listed(&peer, "Ask Codex"));
    let selection = json!({ "instanceId": "codex", "model": "gpt-now" });
    assert_eq!(row["modelSelection"], selection, "{row:#}");
    program.end();
}

#[test]
fn a_chat_of_a_signed_out_account_waits_for_a_model_the_account_has() {
    let pc = Pc::new();
    let codex = pc.folders.path("home/.codex");
    codex_account(&codex, &json!({ "signedOut": true }));
    let program = pc.start();
    let peer = Peer::connect(&program);
    let report = import(&peer, json!({}));
    assert_eq!(
        outcome(&report, &format!("chat:codex:{CODEX}")),
        "added",
        "{report:?}"
    );
    let (id, _) = wait("Ask Codex", || listed(&peer, "Ask Codex"));

    // Nobody can say yet which models there are, so nothing is sent.
    peer.call::<m::DispatchCommand>(json!({
        "type": "message.dispatch",
        "commandId": "command:early",
        "createdBy": "user",
        "creationSource": "web",
        "threadId": id,
        "messageId": "message:early",
        "text": "Too early",
        "attachments": [],
        "dispatchMode": { "type": "start_immediately" },
    }))
    .unwrap();
    wait("the turn does not fail", || {
        let (_, row) = listed(&peer, "Ask Codex")?;
        (row["status"] == "failed").then_some(())
    });
    let resumed = || {
        let mut opened = pc.opened();
        opened.retain(|entry| entry["session"] == CODEX);
        opened
    };
    assert_eq!(resumed(), Vec::<Value>::new());

    codex_account(&codex, &json!({ "models": ["gpt-now"] }));
    talk(&peer, &id, "Carry on, please", "codex");
    let [entry] = &resumed()[..] else {
        panic!("{:#?}", pc.opened());
    };
    assert_eq!(entry["model"], "gpt-now", "{entry:#}");
    let (_, row) = wait("Ask Codex", || listed(&peer, "Ask Codex"));
    let selection = json!({ "instanceId": "codex", "model": "gpt-now" });
    assert_eq!(row["modelSelection"], selection, "{row:#}");
    program.end();
}

#[test]
fn chats_of_the_programs_themselves_go_on_without_orca() {
    let pc = Pc::new();
    let home = pc.folders.path("home");
    let orca = pc.account.ancestors().nth(3).unwrap();
    std::fs::remove_dir_all(orca).unwrap();
    let theirs = [home.join(".claude/projects"), home.join(".codex/sessions")];
    let transcripts = || {
        let files = theirs.iter().flat_map(|folder| all(folder));
        let files = files.filter(|path| path.is_file());
        files
            .map(|path| (std::fs::read(&path).unwrap(), path))
            .collect::<Vec<_>>()
    };
    let before = transcripts();
    let program = pc.start();
    let peer = Peer::connect(&program);
    assert_eq!(
        peer.call::<m::OrcaScan>(json!({})).unwrap()["scan"],
        Value::Null
    );

    let scan = || peer.call::<m::ProgramsScan>(json!({})).unwrap()["scan"].clone();
    let found = scan();
    let chat = |provider: &str, id: &str| format!("chat:{provider}:{id}");
    let taken = [
        chat("claude", CLAUDE),
        chat("claude", OPEN),
        chat("codex", CODEX),
    ];
    let mut listed_chats: Vec<_> = (found["chats"].as_array().unwrap().iter())
        .map(|chat| chat["key"].as_str().unwrap())
        .collect();
    listed_chats.sort_unstable();
    assert_eq!(listed_chats, taken, "{found:#}");
    assert_eq!(found["projects"].as_array().unwrap().len(), 1, "{found:#}");
    assert_eq!(found["accounts"], json!([]));

    let choices = json!({ "items": { chat("claude", OPEN): "copy" } });
    let first = import_by::<m::ProgramsImport>(&peer, choices.clone());
    let second = import_by::<m::ProgramsImport>(&peer, choices);
    for key in &taken {
        assert_eq!(outcome(&first, key), "added", "{first:?}");
        assert_eq!(outcome(&second, key), "alreadyThere", "{second:?}");
    }
    assert_eq!(scan()["present"].as_array().unwrap().len(), 4);

    for (title, session, method, name) in [
        ("Ask Claude", CLAUDE, "resume", "claude"),
        ("Still open", OPEN, "fork", "claude"),
        ("Ask Codex", CODEX, "thread/resume", "codex"),
    ] {
        let (id, _) = wait(title, || listed(&peer, title));
        let said = talk(&peer, &id, "Carry on, please", name);
        assert!(said.iter().any(|text| text == title), "{said:?}");
        let opened = pc.opened();
        let entry = opened.iter().find(|entry| entry["session"] == session);
        let entry = entry.unwrap_or_else(|| panic!("{title}: {opened:#?}"));
        assert_eq!(entry["method"], method, "{entry:#}");
        // The program's own default folder: its variable is not set.
        assert_eq!(entry["home"], Value::Null, "{entry:#}");
    }
    assert_eq!(transcripts(), before);
    program.end();
}
