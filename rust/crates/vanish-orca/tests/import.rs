//! A whole import from an invented PC: Orca's databases held open as by a running Orca, and the
//! three vendors' folders.

#![allow(clippy::unwrap_used, clippy::panic, clippy::type_complexity)]

mod support;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::Connection;
use serde_json::{Value, json};
use support::{Pc, put};
use vanish_orca::{
    Access, Account, Chat, Choice, Choices, Continuation, Host, HostError, Kind, Lookup, NewChat,
    Outcome, Project, Provider, Report, Scan, Server, apply, clean_environment, read_history, scan,
};

const THREAD: &str = "11111111-2222-3333-4444-555555555555";
const REWOUND: &str = "22222222-2222-3333-4444-555555555555";
const ARCHIVED: &str = "33333333-2222-3333-4444-555555555555";
const ORCA_ONLY: &str = "44444444-2222-3333-4444-555555555555";
const SUBAGENT: &str = "55555555-2222-3333-4444-555555555555";

fn lines(records: &[Value]) -> String {
    records.iter().map(|r| format!("{r}\n")).collect()
}

fn claude_session(pc: &Pc, id: &str, cwd: &Path, request: &str) {
    pc.write(
        &format!(".claude/projects/demo/{id}.jsonl"),
        &lines(&[
            json!({"type": "user", "sessionId": id, "cwd": cwd, "message": {"content": request}}),
            json!({"type": "assistant", "sessionId": id, "message": {"model": "m", "content": "ok"}}),
        ]),
    );
}

fn codex_records(id: &str, cwd: &Path, request: &str) -> Vec<Value> {
    vec![
        json!({"type": "session_meta", "payload": {"id": id, "cwd": cwd, "thread_source": "user"}}),
        json!({"type": "event_msg", "payload": {"type": "user_message", "message": request}}),
        json!({"type": "response_item", "payload": {"type": "message", "role": "assistant",
            "content": [{"type": "output_text", "text": "ok"}]}}),
    ]
}

fn rollout(folder: &str, name: &str) -> String {
    format!("{folder}/sessions/2026/01/02/rollout-2026-01-02T03-04-05-{name}.jsonl")
}

fn agy(pc: &Pc, app: &str, id: &str, request: &str) {
    pc.write(
        &format!(".gemini/{app}/brain/{id}/.system_generated/logs/transcript.jsonl"),
        &lines(&[
            json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT",
                "content": format!("<USER_REQUEST>\n{request}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>x</ADDITIONAL_METADATA>")}),
            json!({"step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE", "content": "ok"}),
            json!({"step_index": 2, "source": "MODEL", "type": "RUN_COMMAND", "content": "tool"}),
        ]),
    );
}

struct Fixture {
    pc: Pc,
    repo: PathBuf,
    /// Held open, so the newest rows are only in the write-ahead logs.
    _orca: [Connection; 2],
}

fn database(path: &Path, sql: &str) -> Connection {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let connection = Connection::open(path).unwrap();
    connection
        .execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    connection.execute_batch(sql).unwrap();
    connection
}

fn fixture() -> Fixture {
    let pc = Pc::new();
    let root = pc.home().parent().unwrap().to_owned();
    let work = root.join("work");
    let (repo, hidden, loose) = (work.join("repo"), work.join("hidden"), work.join("loose"));
    let worktree = work.join("repo-feature");
    for folder in [
        &repo.join(".git/worktrees/repo-feature"),
        &hidden,
        &loose,
        &worktree,
    ] {
        std::fs::create_dir_all(folder).unwrap();
    }
    put(
        &worktree.join(".git"),
        &format!("gitdir: {}/.git/worktrees/repo-feature\n", repo.display()),
    );

    // Orca.
    put(
        &pc.orca().join("orca-profile-index.json"),
        r#"{"activeProfileId":"local-default"}"#,
    );
    let profile = database(
        &pc.orca().join("profiles/local-default/profile-state.db"),
        "CREATE TABLE profile_state_documents(domain TEXT PRIMARY KEY, payload TEXT, revision INTEGER);
         CREATE TABLE profile_state_document_parts_meta(domain TEXT PRIMARY KEY, legacy_revision INTEGER);
         CREATE TABLE profile_state_document_parts(domain TEXT, part_key TEXT, payload TEXT, ordinal INTEGER);",
    );
    let insert = |domain: &str, payload: Value| {
        profile
            .execute(
                "INSERT INTO profile_state_documents VALUES (?1, ?2, 7)",
                (domain, payload.to_string()),
            )
            .unwrap();
    };
    insert(
        "repos",
        json!([
            {"id": "r1", "path": repo, "displayName": "Repo", "kind": "git"},
            {"id": "r2", "path": hidden, "displayName": "Hidden", "kind": "folder", "hiddenAt": 1},
            {"id": "r3", "path": "/srv/far", "displayName": "Far", "executionHostId": "ssh:a"},
        ]),
    );
    insert(
        "settings",
        json!({"claudeManagedAccounts": [
            {"id": "a1", "email": "one@example.invalid", "managedAuthRuntime": "host"},
            {"id": "a2", "email": "two@example.invalid", "managedAuthRuntime": "wsl"},
        ], "activeClaudeManagedAccountId": "a1"}),
    );
    insert(
        "sshTargets",
        json!([{"id": "a", "label": "box", "configHost": "box", "host": "box.invalid",
            "port": 2222, "username": "me", "orcadFence": {"environmentId": "e"}}]),
    );
    insert("worktreeMeta", json!({}));
    profile
        .execute_batch("INSERT INTO profile_state_document_parts_meta VALUES ('worktreeMeta', 7)")
        .unwrap();
    // A worktree Orca remembers and the disk no longer has.
    profile
        .execute(
            "INSERT INTO profile_state_document_parts VALUES ('worktreeMeta', ?1, '{}', 1)",
            [json!([format!("r1::{}", work.join("removed").display())]).to_string()],
        )
        .unwrap();
    profile
        .execute(
            "INSERT INTO profile_state_document_parts VALUES ('worktreeMeta', ?1, ?2, 0)",
            (
                json!([format!("r1::{}", worktree.display())]).to_string(),
                json!({"displayName": "feature"}).to_string(),
            ),
        )
        .unwrap();
    let account_home = pc.orca().join("claude-profiles/a1/home");
    std::fs::create_dir_all(&account_home).unwrap();
    let chats = database(
        &pc.orca().join("agent-session-domain.db"),
        "CREATE TABLE agent_session_records(session_id TEXT, record_json TEXT);",
    );
    chats
        .execute(
            "INSERT INTO agent_session_records VALUES ('orca-id', ?1)",
            [
                json!({"providerHandleChain": [{"handle": {"sessionId": "plain"}}],
                "accountHome": {"variable": "CLAUDE_CONFIG_DIR", "path": account_home}})
                .to_string(),
            ],
        )
        .unwrap();

    // Claude.
    claude_session(&pc, "plain", &repo, "Plain chat");
    claude_session(&pc, "tree", &worktree, "Worktree chat");
    claude_session(&pc, "open", &repo, "Open chat");
    claude_session(&pc, "gone", &work.join("gone"), "Folder is gone");
    claude_session(&pc, "loose", &loose, "Unlisted folder");
    claude_session(&pc, "removed", &work.join("removed"), "Removed worktree");
    claude_session(
        &pc,
        "scratch",
        &pc.orca().join("claude-profiles"),
        "Inside Orca",
    );
    pc.write(
        ".claude/sessions/1.json",
        &json!({"pid": std::process::id(), "sessionId": "open"}).to_string(),
    );
    pc.write(
        ".claude/sessions/2.json",
        &json!({"pid": 4_000_000_000_u32, "sessionId": "plain"}).to_string(),
    );

    // Codex: a rewound thread, a compressed one, one only Orca has, a subagent.
    let original = lines(&codex_records(THREAD, &repo, "First request"));
    pc.write(
        &rollout(".codex", THREAD),
        &format!(
            "{original}{}",
            lines(&codex_records(THREAD, &repo, "Undone"))
        ),
    );
    let mut rewound = codex_records(THREAD, &repo, "Second try");
    rewound[0]["payload"]["history_base"] =
        json!({"thread_id": THREAD, "end_byte_offset": original.len()});
    pc.write(
        &rollout(".codex", &format!("{THREAD}_{REWOUND}")),
        &lines(&rewound),
    );
    // Two frames, as an appended file has.
    let mut compressed = Vec::new();
    for record in codex_records(ARCHIVED, &repo, "Archived request") {
        compressed.extend(ruzstd::encoding::compress_to_vec(
            lines(&[record]).as_bytes(),
            ruzstd::encoding::CompressionLevel::Fastest,
        ));
    }
    let archived = pc.home().join(format!(
        ".codex/archived_sessions/rollout-2026-01-02T03-04-05-{ARCHIVED}.jsonl.zst"
    ));
    put(&archived, "");
    std::fs::write(&archived, compressed).unwrap();
    pc.write(
        ".codex/session_index.jsonl",
        &lines(&[json!({"id": ARCHIVED, "thread_name": "Named thread"})]),
    );
    pc.write(&format!(".codex/thread-writer-locks/{ARCHIVED}.lock"), "");
    put(
        &pc.orca()
            .join(rollout("codex-runtime-home/home", ORCA_ONLY)),
        &lines(&codex_records(ORCA_ONLY, &repo, "Only Orca has this")),
    );
    let mut sub = codex_records(SUBAGENT, &repo, "Task");
    sub[0]["payload"]["thread_source"] = json!("subagent");
    pc.write(&rollout(".codex", SUBAGENT), &lines(&sub));

    // Antigravity: one from agy, one from the app, one subagent.
    agy(&pc, "antigravity-cli", "cli", "From agy");
    pc.write(".gemini/antigravity-cli/conversations/cli.db", "");
    agy(&pc, "antigravity", "app", "From the app");
    agy(&pc, "antigravity", "child", "Delegated");
    let uri = url::Url::from_file_path(&repo).unwrap().to_string();
    for (app, id, parent) in [
        ("antigravity-cli", "cli", ""),
        ("antigravity", "app", ""),
        ("antigravity", "child", "app"),
    ] {
        database(
            &pc.home()
                .join(format!(".gemini/{app}/conversation_summaries.db")),
            "CREATE TABLE IF NOT EXISTS conversation_summaries(conversation_id TEXT, title TEXT,
                workspace_uris TEXT, parent_conversation_id TEXT);",
        )
        .execute(
            "INSERT INTO conversation_summaries VALUES (?1, '', ?2, ?3)",
            (id, json!([uri]).to_string(), parent),
        )
        .unwrap();
    }

    Fixture {
        pc,
        repo,
        _orca: [profile, chats],
    }
}

fn chat<'a>(found: &'a Scan, session: &str) -> &'a Chat {
    found
        .chats
        .iter()
        .find(|c| c.session_id == session)
        .unwrap_or_else(|| panic!("no chat {session}"))
}

fn snapshot(folder: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            snapshot(&path, out);
        } else {
            // SQLite's shared-memory index changes on any read by its owner; nothing reads it here.
            let bytes = std::fs::read(&path).unwrap_or_default();
            out.insert(path, bytes);
        }
    }
}

/// What the core would keep.
#[derive(Default)]
struct Store {
    rows: Mutex<Vec<String>>,
    chats: Mutex<Vec<(String, bool, usize, Option<String>)>>,
    fail_once: Mutex<HashSet<String>>,
}

impl Store {
    fn add(&self, key: String) -> Result<String, HostError> {
        if self.fail_once.lock().unwrap().remove(&key) {
            return Err(HostError("disk full".to_owned()));
        }
        let mut rows = self.rows.lock().unwrap();
        assert!(!rows.contains(&key), "added twice: {key}");
        rows.push(key.clone());
        Ok(key)
    }
}

fn account_key(account: &Account) -> String {
    let label = (account.access == Access::NeedsSignIn).then_some(&account.label);
    format!(
        "account {:?} {:?} {label:?}",
        account.provider, account.folder
    )
}

fn server_key(server: &Server) -> String {
    format!("server {:?} {}:{}", server.user, server.host, server.port)
}

fn chat_key(provider: Provider, session: &str) -> String {
    format!("chat {provider:?} {session}")
}

impl Host for Store {
    async fn find(&self, item: Lookup<'_>) -> Result<Option<String>, HostError> {
        let key = match item {
            Lookup::Account(account) => account_key(account),
            Lookup::Server(server) => server_key(server),
            Lookup::Project(path) => format!("project {}", path.display()),
            Lookup::Chat {
                provider,
                session_id,
            } => chat_key(provider, session_id),
        };
        Ok(self.rows.lock().unwrap().contains(&key).then_some(key))
    }

    async fn add_account(&self, account: &Account) -> Result<String, HostError> {
        self.add(account_key(account))
    }

    async fn add_server(&self, server: &Server) -> Result<String, HostError> {
        self.add(server_key(server))
    }

    async fn add_project(&self, project: &Project) -> Result<String, HostError> {
        self.add(format!("project {}", project.path.display()))
    }

    async fn add_chat(&self, new: NewChat<'_>) -> Result<String, HostError> {
        let id = self.add(chat_key(new.chat.provider, &new.chat.session_id))?;
        self.chats.lock().unwrap().push((
            new.chat.session_id.clone(),
            new.fork,
            new.history.messages.len(),
            new.account_id.map(str::to_owned),
        ));
        Ok(id)
    }
}

fn outcome<'a>(report: &'a Report, key: &str) -> &'a Outcome {
    &report
        .items
        .iter()
        .find(|(_, k, _)| k == key)
        .unwrap_or_else(|| panic!("no report for {key}"))
        .2
}

fn texts(chat: &Chat) -> Vec<String> {
    read_history(chat.provider, &chat.transcript)
        .unwrap()
        .messages
        .into_iter()
        .map(|m| m.text)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn scans_without_writing_and_imports_resumably() {
    let fixture = fixture();
    let root = fixture.pc.home().parent().unwrap().to_owned();
    let mut before = BTreeMap::new();
    snapshot(&root, &mut before);

    let found = scan(fixture.pc.options()).await.unwrap();

    let mut after = BTreeMap::new();
    snapshot(&root, &mut after);
    assert!(before == after, "the scan changed a file");

    // Accounts and servers.
    let labels: Vec<_> = found
        .accounts
        .iter()
        .map(|a| (a.provider, a.label.as_str()))
        .collect();
    assert_eq!(
        labels,
        [
            (Provider::Claude, "Default"),
            (Provider::Claude, "one@example.invalid"),
            (Provider::Codex, "Default"),
            (Provider::Antigravity, "Default"),
        ]
    );
    assert!(found.accounts[1].selected);
    assert!(
        found.accounts[1]
            .folder
            .as_ref()
            .unwrap()
            .ends_with("a1/home")
    );
    let [server] = found.servers.as_slice() else {
        panic!("one server");
    };
    assert_eq!((server.host.as_str(), server.port), ("box.invalid", 2222));
    let reasons: Vec<&str> = found.left_out.iter().map(|l| l.reason.as_str()).collect();
    for wanted in [
        "WSL accounts are not supported.",
        "Only projects on this PC are imported.",
        "Orca keeps them on the server itself; import them there.",
        "They belong to another chat.",
        "They hold no request of yours.",
    ] {
        assert!(reasons.contains(&wanted), "{wanted}: {reasons:?}");
    }

    // Projects: Orca's two and the folder only chats know.
    let names: Vec<_> = found
        .projects
        .iter()
        .map(|p| (p.name.as_str(), p.hidden, p.from_chats, p.worktrees.len()))
        .collect();
    assert_eq!(
        names,
        [
            ("Repo", false, false, 1),
            ("Hidden", true, false, 0),
            ("loose", false, true, 0)
        ]
    );
    let repo_key = found.projects[0].key.clone();

    // Chats.
    assert_eq!(found.chats.len(), 12);
    assert_eq!(chat(&found, "removed").project.as_ref(), Some(&repo_key));
    assert_eq!(chat(&found, "tree").project.as_ref(), Some(&repo_key));
    assert_eq!(
        chat(&found, "plain").account.as_deref(),
        Some("account:claude:a1")
    );
    assert!(!chat(&found, "plain").open);
    assert!(chat(&found, "open").open);
    assert!(chat(&found, ARCHIVED).open);
    assert_eq!(chat(&found, ARCHIVED).title, "Named thread");
    assert_eq!(texts(chat(&found, ARCHIVED)), ["Archived request", "ok"]);
    assert_eq!(
        texts(chat(&found, THREAD)),
        ["First request", "ok", "Second try", "ok"]
    );
    let history_only = |session: &str| match &chat(&found, session).continuation {
        Continuation::HistoryOnly { reason } => reason.clone(),
        other => panic!("{session}: {other:?}"),
    };
    assert_eq!(history_only("gone"), "Its folder no longer exists.");
    assert_eq!(
        history_only("scratch"),
        "It ran in a scratch folder inside Orca's data."
    );
    assert_eq!(
        history_only(ORCA_ONLY),
        "It exists only in Orca's own Codex folder."
    );
    assert!(history_only("app").starts_with("agy cannot resume"));
    assert!(matches!(
        chat(&found, "cli").continuation,
        Continuation::Antigravity { .. }
    ));
    assert_eq!(chat(&found, "cli").title, "From agy");
    assert_eq!(chat(&found, "cli").project.as_ref(), Some(&repo_key));
    assert_eq!(texts(chat(&found, "cli")), ["From agy", "ok"]);

    // First import, with one write failing.
    let store = Store::default();
    store
        .fail_once
        .lock()
        .unwrap()
        .insert(chat_key(Provider::Claude, "tree"));
    let first = apply(&found, &Choices::default(), &store).await;
    assert_eq!(
        outcome(&first, "chat:claude:tree"),
        &Outcome::Failed("disk full".to_owned())
    );
    assert_eq!(outcome(&first, "chat:claude:plain"), &Outcome::Added);
    assert!(
        matches!(outcome(&first, "chat:claude:open"), Outcome::Skipped(r) if r.starts_with("Another program"))
    );
    assert_eq!(
        outcome(&first, "chat:claude:gone"),
        &Outcome::Skipped("Its folder no longer exists.".to_owned())
    );
    assert_eq!(
        outcome(&first, &found.projects[1].key),
        &Outcome::Skipped("Hidden in Orca.".to_owned())
    );
    // plain, loose, the rewound thread and agy's own.
    assert_eq!(first.count(Kind::Chat, |o| *o == Outcome::Added), 4);
    assert_eq!(first.count(Kind::Project, |o| *o == Outcome::Added), 2);

    // Again: only what failed is new.
    let second = apply(&found, &Choices::default(), &store).await;
    assert_eq!(second.count(Kind::Chat, |o| *o == Outcome::Added), 1);
    assert_eq!(second.count(Kind::Chat, |o| *o == Outcome::AlreadyThere), 4);
    assert_eq!(
        second.count(Kind::Account, |o| *o != Outcome::AlreadyThere),
        0
    );
    assert_eq!(
        second.count(Kind::Server, |o| *o != Outcome::AlreadyThere),
        0
    );

    // Copies of open chats, and the ones that can only be shown.
    let choices = Choices {
        items: [("chat:claude:open".to_owned(), Choice::Copy)].into(),
        history_only: true,
        ..Choices::default()
    };
    let third = apply(&found, &choices, &store).await;
    assert_eq!(outcome(&third, "chat:claude:open"), &Outcome::Added);
    assert_eq!(outcome(&third, "chat:antigravity:app"), &Outcome::Added);
    assert_eq!(
        outcome(&third, "chat:claude:gone"),
        &Outcome::Skipped("Its folder no longer exists.".to_owned())
    );
    assert_eq!(outcome(&third, "chat:claude:removed"), &Outcome::Added);
    let chats = store.chats.lock().unwrap();
    let (_, fork, messages, account) = chats.iter().find(|c| c.0 == "open").unwrap();
    assert!(*fork && *messages == 2 && account.is_none());
    let (_, fork, _, account) = chats.iter().find(|c| c.0 == "plain").unwrap();
    assert!(!fork && account.is_some());
    assert!(fixture.repo.is_dir());
}

#[test]
fn a_vendor_program_gets_none_of_orcas_additions() {
    let data = Path::new(if cfg!(windows) {
        r"C:\data\orca"
    } else {
        "/data/orca"
    });
    let inside = data.join("claude-profiles/a/home");
    let shims = data.join("shims");
    let tools = data.with_file_name("tools");
    let path = std::env::join_paths([&shims, &tools]).unwrap();
    let cleaned = clean_environment(
        [
            ("ORCA_PANE_KEY".into(), "1".into()),
            ("CLAUDE_CONFIG_DIR".into(), inside.into_os_string()),
            ("CODEX_HOME".into(), tools.clone().into_os_string()),
            ("PATH".into(), path),
        ],
        data,
    );
    let names: Vec<_> = cleaned.keys().map(|k| k.to_str().unwrap()).collect();
    assert_eq!(names, ["CODEX_HOME", "PATH"]);
    assert_eq!(
        cleaned[std::ffi::OsStr::new("PATH")],
        tools.into_os_string()
    );
}
