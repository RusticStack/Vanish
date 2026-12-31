//! What is there to take over.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::types::{Account, Chat, Continuation, LeftOut, Project, Provider, Scan};
use crate::{Error, antigravity, claude, codex, files, folders, orca};

impl Scan {
    /// Keep a fresh view of the reviewed items, including whether their writers are still open.
    ///
    /// # Errors
    /// If an item disappeared, so the results cannot silently omit it.
    pub fn restrict_to(&mut self, keys: &[String]) -> Result<(), &'static str> {
        let mut pending: HashSet<_> = keys.iter().map(String::as_str).collect();
        self.accounts.retain(|a| pending.remove(a.key.as_str()));
        self.projects.retain(|p| pending.remove(p.key.as_str()));
        self.chats.retain(|c| pending.remove(c.key.as_str()));
        if pending.is_empty() {
            Ok(())
        } else {
            Err("The list changed since you reviewed it. Look again before moving over.")
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// The user's home folder.
    pub home: PathBuf,
    /// Orca's user data folder.
    pub orca_data: PathBuf,
    /// The `orca` program; without it only the databases are read.
    pub orca_program: Option<PathBuf>,
    /// Folders whose chats are throwaways, such as the system's temporary folder.
    pub scratch: Vec<PathBuf>,
}

impl ScanOptions {
    /// The places of the user who runs this process. `None` without a home folder.
    #[must_use]
    pub fn for_this_user() -> Option<Self> {
        let home = std::env::home_dir()?;
        Some(Self {
            orca_data: orca::data_folder(&home),
            orca_program: orca::program(),
            scratch: vec![std::env::temp_dir()],
            home,
        })
    }

    /// The usual places below another home folder, without Orca's program. For tests.
    #[must_use]
    pub fn below(home: PathBuf) -> Self {
        let data = if cfg!(windows) {
            "AppData/Roaming/orca"
        } else {
            ".config/orca"
        };
        Self {
            orca_data: home.join(data),
            orca_program: None,
            scratch: Vec::new(),
            home,
        }
    }
}

/// Reads Orca and the vendors' folders. Changes nothing.
///
/// # Errors
///
/// When there is no Orca data folder.
pub async fn scan(options: ScanOptions) -> Result<Scan, Error> {
    if !options.orca_data.is_dir() {
        return Err(Error::NoOrca(options.orca_data));
    }
    let lists = orca::lists(options.orca_program.as_deref()).await;
    tokio::task::spawn_blocking(move || assemble(&options, Some(&lists)))
        .await
        .map_err(|error| Error::Task(error.to_string()))
}

/// Reads what the person's own Claude Code and Codex keep in the home folder, for who does not come
/// from Orca. `None` when neither holds a chat. Changes nothing.
///
/// # Errors
///
/// When the work stopped unexpectedly.
pub async fn scan_programs(mut options: ScanOptions) -> Result<Option<Scan>, Error> {
    // Codex makes a folder per chat in the second one when it is started without a project.
    let throwaways = ["Downloads", "Documents/Codex"].map(|name| options.home.join(name));
    options.scratch.extend(throwaways);
    let found = tokio::task::spawn_blocking(move || assemble(&options, None))
        .await
        .map_err(|error| Error::Task(error.to_string()))?;
    Ok((!found.chats.is_empty()).then_some(found))
}

/// Which of these processes run now. `tasklist` took three minutes on a loaded PC, so ask the
/// system directly. When it cannot be asked, all count as running: a chat wrongly taken for open can
/// still be copied, a chat wrongly taken for closed would be written twice.
fn running(pids: &[u32]) -> HashSet<u32> {
    let wanted: Vec<Pid> = pids.iter().copied().map(Pid::from_u32).collect();
    let Ok(mut system) = System::new() else {
        return pids.iter().copied().collect();
    };
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&wanted),
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    pids.iter()
        .copied()
        .filter(|pid| system.process(Pid::from_u32(*pid)).is_some())
        .collect()
}

/// Claude Code keeps one `sessions/<pid>.json` per running session in its config folder.
fn open_claude_sessions(config_dirs: &[PathBuf]) -> HashSet<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Session {
        pid: u32,
        session_id: String,
    }
    let sessions: Vec<Session> = config_dirs
        .iter()
        .flat_map(|dir| files::entries(&dir.join("sessions")))
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .filter_map(|path| {
            vanish_contracts::json::from_str(&std::fs::read_to_string(path).ok()?).ok()
        })
        .collect();
    let pids: Vec<u32> = sessions.iter().map(|session| session.pid).collect();
    let running = running(&pids);
    sessions
        .into_iter()
        .filter(|session| running.contains(&session.pid))
        .map(|session| session.session_id)
        .collect()
}

#[derive(Default)]
struct Tally(Vec<(String, String, u32)>);

impl Tally {
    fn add(&mut self, what: &str, reason: &str) {
        match self.0.iter_mut().find(|(w, r, _)| w == what && r == reason) {
            Some((.., count)) => *count += 1,
            None => self.0.push((what.to_owned(), reason.to_owned(), 1)),
        }
    }

    fn into_left_out(self) -> impl Iterator<Item = LeftOut> {
        self.0.into_iter().map(|(what, reason, count)| LeftOut {
            what: format!("{count} {what}"),
            reason,
        })
    }
}

struct Found {
    chats: Vec<Chat>,
    tally: Tally,
}

fn chat(
    provider: Provider,
    session_id: String,
    title: String,
    cwd: Option<PathBuf>,
    created_at: Option<String>,
    transcript: PathBuf,
    continuation: Continuation,
) -> Chat {
    Chat {
        key: format!("chat:{}:{session_id}", provider.as_str()),
        provider,
        title,
        account: None,
        cwd,
        project: None,
        created_at,
        updated_at: files::iso(files::modified_ms(&transcript)),
        continuation,
        open: false,
        transcript,
        session_id,
    }
}

/// The account whose folder this is.
fn account_of(accounts: &[Account], provider: Provider, folder: &Path) -> Option<String> {
    let wanted = folders::key(&files::real(folder));
    accounts
        .iter()
        .filter(|a| a.provider == provider)
        .find(|a| {
            a.folder
                .as_ref()
                .is_some_and(|f| folders::key(&files::real(f)) == wanted)
        })
        .map(|a| a.key.clone())
}

/// Where the account folders chats were held with keep their sessions, links resolved. Orca links
/// them to the default account's; one that does not reach a session cannot continue it.
fn session_folders<'a>(orca: &'a orca::Found, name: &str) -> HashMap<&'a Path, PathBuf> {
    let mut found = HashMap::new();
    for folder in orca.sessions.values().filter_map(|s| s.folder.as_ref()) {
        found
            .entry(folder.as_path())
            .or_insert_with(|| files::real(&folder.join(name)));
    }
    found
}

fn claude_chats(options: &ScanOptions, orca: &orca::Found, found: &mut Found) {
    let shared = options.home.join(".claude");
    let dirs: Vec<PathBuf> = std::iter::once(shared.clone())
        .chain(
            orca.accounts
                .iter()
                .filter(|a| a.provider == Provider::Claude)
                .filter_map(|a| a.folder.clone()),
        )
        .collect();
    let open = open_claude_sessions(&dirs);
    let shared_projects = files::real(&shared.join("projects"));
    let held_in = session_folders(orca, "projects");
    let mut folders_seen = HashSet::new();
    let mut ids = HashSet::new();
    for dir in &dirs {
        // Account folders link `projects` to the shared one.
        let projects = files::real(&dir.join("projects"));
        if !folders_seen.insert(projects.clone()) {
            continue;
        }
        let own = (projects != shared_projects).then(|| dir.clone());
        for path in claude::transcripts(&projects) {
            let summary = match claude::summarize(&path) {
                Ok(Some(summary)) => summary,
                Ok(None) => {
                    found
                        .tally
                        .add("Claude transcripts", "They hold no conversation.");
                    continue;
                }
                Err(_) => {
                    found
                        .tally
                        .add("Claude transcripts", "They could not be read.");
                    continue;
                }
            };
            if !ids.insert(summary.session_id.clone()) {
                continue;
            }
            let mut one = chat(
                Provider::Claude,
                summary.session_id,
                summary.title,
                summary.cwd.map(PathBuf::from),
                summary.created_at,
                path,
                Continuation::Claude {
                    only_config_dir: own.clone(),
                },
            );
            one.account = orca
                .sessions
                .get(&one.key)
                .and_then(|s| s.folder.as_ref())
                .filter(|folder| held_in.get(folder.as_path()) == Some(&projects))
                .or(own.as_ref())
                .and_then(|folder| account_of(&orca.accounts, Provider::Claude, folder));
            one.open = open.contains(&one.session_id);
            found.chats.push(one);
        }
    }
}

/// `others` are the Codex homes besides `~/.codex`.
fn codex_chats(options: &ScanOptions, orca: &orca::Found, others: Vec<PathBuf>, found: &mut Found) {
    let homes: Vec<PathBuf> = std::iter::once(options.home.join(".codex"))
        .chain(others)
        .collect();
    let orca_runtime = folders::key(&options.orca_data.join("codex-runtime-home"));
    let held_in = session_folders(orca, "sessions");
    let mut names = HashMap::new();
    for home in homes.iter().rev() {
        names.extend(codex::thread_names(home));
    }
    // Per thread: the earliest home that has it, then its newest rollout there.
    let mut threads: HashMap<String, (usize, i64, PathBuf)> = HashMap::new();
    let mut walked = HashSet::new();
    for (rank, home) in homes.iter().enumerate() {
        if !walked.insert(files::real(&home.join("sessions"))) {
            continue;
        }
        for path in codex::rollouts(home) {
            let Some((thread, _)) = codex::rollout_ids(&path) else {
                continue;
            };
            let candidate = (rank, files::modified_ms(&path), path.clone());
            threads
                .entry(thread.to_owned())
                .and_modify(|held| {
                    if candidate.0 == held.0 && (candidate.1, &candidate.2) > (held.1, &held.2) {
                        held.clone_from(&candidate);
                    }
                })
                .or_insert(candidate);
        }
    }
    let mut threads: Vec<_> = threads.into_iter().collect();
    threads.sort();
    for (_, (rank, _, path)) in threads {
        let summary = match codex::summarize(&path) {
            Ok(codex::Scanned::Chat(summary)) => summary,
            Ok(codex::Scanned::Internal) => {
                found
                    .tally
                    .add("Codex subagent threads", "They belong to another chat.");
                continue;
            }
            Ok(codex::Scanned::Empty) => {
                found
                    .tally
                    .add("Codex rollouts", "They hold no conversation.");
                continue;
            }
            Err(_) => {
                found.tally.add("Codex rollouts", "They could not be read.");
                continue;
            }
        };
        let home = &homes[rank];
        let continuation = if rank == 0 {
            Continuation::Codex {
                only_codex_home: None,
            }
        } else if folders::within(&folders::key(home), &orca_runtime) {
            Continuation::HistoryOnly {
                reason: "It exists only in Orca's own Codex folder.".to_owned(),
            }
        } else {
            Continuation::Codex {
                only_codex_home: Some(home.clone()),
            }
        };
        let title = names
            .get(&summary.session_id)
            .and_then(|name| crate::transcript::title_line(name))
            .or(summary.title)
            .unwrap_or_else(|| "Imported thread".to_owned());
        let sessions = files::real(&home.join("sessions"));
        let mut one = chat(
            Provider::Codex,
            summary.session_id,
            title,
            summary.cwd.map(PathBuf::from),
            summary.created_at,
            path,
            continuation,
        );
        one.account = orca
            .sessions
            .get(&one.key)
            .and_then(|s| s.folder.as_ref())
            .filter(|folder| held_in.get(folder.as_path()) == Some(&sessions))
            .or((rank > 0).then_some(home))
            .and_then(|folder| account_of(&orca.accounts, Provider::Codex, folder));
        // Codex removes a thread's lock when its writer lets go.
        one.open = homes.iter().any(|home| {
            home.join("thread-writer-locks")
                .join(format!("{}.lock", one.session_id))
                .exists()
        });
        found.chats.push(one);
    }
}

fn antigravity_chats(options: &ScanOptions, found: &mut Found, warnings: &mut Vec<String>) {
    let gemini = options.home.join(".gemini");
    // Resumable stores first: a conversation is listed once, from the best place.
    let stores = [
        (gemini.join("antigravity-cli"), Some("antigravity-cli")),
        (gemini.join("antigravity-acp"), Some("antigravity-acp")),
        (gemini.join("antigravity"), None),
        (gemini.join("antigravity-ide"), None),
    ]
    .into_iter()
    .chain(
        orca::antigravity_slots(&options.orca_data, &options.home)
            .into_iter()
            .map(|slot| (slot, None)),
    )
    .collect::<Vec<_>>();

    let mut listed: HashMap<String, antigravity::Listed> = HashMap::new();
    let mut folder_of = HashMap::new();
    for (app_data, _) in &stores {
        match antigravity::summaries(app_data) {
            Ok(rows) => {
                for (id, row) in rows {
                    let held = listed.entry(id).or_default();
                    held.title = held.title.take().or(row.title);
                    held.cwd = held.cwd.take().or(row.cwd);
                    held.parent |= row.parent;
                }
            }
            Err(error) => warnings.push(format!(
                "An Antigravity conversation index could not be read: {error}."
            )),
        }
        folder_of.extend(antigravity::last_conversations(app_data));
    }

    let mut ids = HashSet::new();
    for (app_data, resumable) in &stores {
        for (id, path) in antigravity::conversations(app_data) {
            if !ids.insert(id.clone()) {
                continue;
            }
            let row = listed.get(&id).cloned().unwrap_or_default();
            let summary = match antigravity::summarize(&path) {
                Ok(Some(summary)) if !row.parent => summary,
                Ok(_) => {
                    found.tally.add(
                        "Antigravity subagent or empty conversations",
                        "They hold no request of yours.",
                    );
                    continue;
                }
                Err(_) => {
                    found
                        .tally
                        .add("Antigravity transcripts", "They could not be read.");
                    continue;
                }
            };
            let database = app_data.join("conversations").join(format!("{id}.db"));
            let continuation = match resumable {
                Some(app) if database.is_file() => Continuation::Antigravity {
                    gemini_dir: gemini.clone(),
                    app_data_dir: (*app).to_owned(),
                },
                _ => Continuation::HistoryOnly {
                    reason: "agy cannot resume a conversation held by the Antigravity app or a \
                             per-chat store."
                        .to_owned(),
                },
            };
            let cwd = row.cwd.or_else(|| folder_of.get(&id).cloned());
            let mut one = chat(
                Provider::Antigravity,
                id.clone(),
                row.title.unwrap_or(summary.title),
                cwd,
                summary.created_at,
                path,
                continuation,
            );
            // SQLite removes the log when the last writer closes.
            one.open =
                std::fs::metadata(app_data.join("conversations").join(format!("{id}.db-wal")))
                    .is_ok_and(|wal| wal.len() > 0);
            found.chats.push(one);
        }
    }
}

/// Gives every chat a project, adding projects for folders that are not listed. The home folder
/// itself becomes one only for who comes from Orca.
fn place(
    options: &ScanOptions,
    from_orca: bool,
    past: &[(PathBuf, String)],
    projects: &mut Vec<Project>,
    chats: &mut [Chat],
) {
    let mut roots: Vec<(String, String)> = Vec::new();
    for project in projects.iter() {
        roots.push((folders::key(&project.path), project.key.clone()));
        for worktree in &project.worktrees {
            roots.push((folders::key(&worktree.path), project.key.clone()));
        }
    }
    // A removed worktree's chats still belong to its project.
    roots.extend(
        past.iter()
            .map(|(folder, key)| (folders::key(folder), key.clone())),
    );
    roots.sort_by_key(|(root, _)| std::cmp::Reverse(root.len()));
    let find = |folder: &str| {
        roots
            .iter()
            .find(|(root, _)| folders::within(folder, root))
            .map(|(_, key)| key.clone())
    };
    let orca_data = folders::key(&options.orca_data);
    let scratch: Vec<String> = options.scratch.iter().map(|s| folders::key(s)).collect();
    let home = folders::key(&options.home);
    let mut added: HashMap<String, Project> = HashMap::new();
    for chat in chats {
        let problem = match &chat.cwd {
            None => Some("Its folder is not recorded."),
            Some(cwd) if folders::within(&folders::key(cwd), &orca_data) => {
                Some("It ran in a scratch folder inside Orca's data.")
            }
            Some(cwd) => {
                let folder = folders::key(cwd);
                let main = folders::main_checkout(cwd);
                chat.project = find(&folder).or_else(|| find(&folders::key(main.as_deref()?)));
                if !cwd.is_dir() {
                    Some("Its folder no longer exists.")
                } else if chat.project.is_some() {
                    None
                } else if scratch.iter().any(|root| folders::within(&folder, root)) {
                    Some("It ran in a temporary folder.")
                } else if !from_orca && folder == home {
                    Some("It ran in your home folder, not in a project.")
                } else {
                    let path = main.unwrap_or_else(|| cwd.clone());
                    let key = folders::project_key(&path);
                    chat.project = Some(key.clone());
                    added.entry(key.clone()).or_insert_with(|| Project {
                        key,
                        name: folders::name(&path),
                        git: path.join(".git").exists(),
                        hidden: false,
                        from_chats: true,
                        missing: false,
                        worktrees: Vec::new(),
                        path,
                    });
                    None
                }
            }
        };
        if let Some(problem) = problem
            && !matches!(chat.continuation, Continuation::HistoryOnly { .. })
        {
            chat.continuation = Continuation::HistoryOnly {
                reason: problem.to_owned(),
            };
        }
    }
    let mut added: Vec<Project> = added.into_values().collect();
    added.sort_by(|a, b| a.key.cmp(&b.key));
    projects.append(&mut added);
}

/// Without `lists`, only the person's own Claude Code and Codex are read.
fn assemble(options: &ScanOptions, lists: Option<&orca::Lists>) -> Scan {
    let mut orca = lists.map_or_else(orca::Found::default, |lists| {
        orca::read(lists, &options.orca_data, &options.home)
    });
    let mut found = Found {
        chats: Vec::new(),
        tally: Tally::default(),
    };
    claude_chats(options, &orca, &mut found);
    let codex_homes = lists.map_or_else(Vec::new, |_| {
        orca::codex_homes(&options.orca_data, &orca.accounts)
    });
    codex_chats(options, &orca, codex_homes, &mut found);
    if lists.is_some() {
        antigravity_chats(options, &mut found, &mut orca.warnings);
        for chat in &mut found.chats {
            if let Some(title) = orca
                .sessions
                .get_mut(&chat.key)
                .and_then(|session| session.title.take())
            {
                chat.title = title;
            }
        }
    }
    place(
        options,
        lists.is_some(),
        &orca.past_worktrees,
        &mut orca.projects,
        &mut found.chats,
    );
    found
        .chats
        .sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.key.cmp(&b.key)));
    orca.left_out.extend(found.tally.into_left_out());
    Scan {
        orca_version: lists.and_then(|lists| lists.version.clone()),
        accounts: orca.accounts,
        servers: orca.servers,
        projects: orca.projects,
        chats: found.chats,
        left_out: orca.left_out,
        warnings: orca.warnings,
    }
}
