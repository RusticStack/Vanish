//! Orca's own data: the `orca` program's listing commands where they say enough, else private
//! copies of its databases. Formats follow stablyai/orca at the tested version.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{Map, Value};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::files;
use crate::types::{Access, Account, LeftOut, Project, Provider, Server, Worktree};

const TESTED_ORCA_VERSION: &str = "1.4.329";

const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const LIST_LIMIT: u64 = 32 * 1024 * 1024;
const COPY_ATTEMPTS: usize = 5;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ReadError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Database(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("the file kept changing while it was copied")]
    Unstable,
}

pub(crate) struct DatabaseCopy {
    _folder: tempfile::TempDir,
    path: PathBuf,
}

impl DatabaseCopy {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

fn stamp(path: &Path) -> Option<(u64, std::time::SystemTime)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.len(), metadata.modified().ok()?))
}

/// A database with its `-wal`, copied to a temporary folder. The original is never opened by SQLite,
/// so its owner sees no lock and no new file.
pub(crate) fn copy_database(source: &Path) -> Result<DatabaseCopy, ReadError> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("copy.db");
    let with_suffix = |base: &Path, suffix: &str| {
        let mut name = base.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    let (wal, wal_copy) = (with_suffix(source, "-wal"), with_suffix(&path, "-wal"));
    for _ in 0..COPY_ATTEMPTS {
        let before = (stamp(source), stamp(&wal));
        std::fs::copy(source, &path)?;
        match std::fs::copy(&wal, &wal_copy) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let _ = std::fs::remove_file(&wal_copy);
            }
            Err(error) => return Err(error.into()),
        }
        if before == (stamp(source), stamp(&wal)) {
            return Ok(DatabaseCopy {
                _folder: folder,
                path,
            });
        }
    }
    Err(ReadError::Unstable)
}

/// The environment for a vendor's program: without what Orca added to it when Vanish was started
/// from an Orca terminal (its hook variables, its injected account folders and wrappers).
#[must_use]
pub fn clean_environment(
    environment: impl IntoIterator<Item = (String, String)>,
    orca_data: &Path,
) -> BTreeMap<String, String> {
    let data = crate::folders::key(orca_data);
    let is_orcas = |folder: &Path| {
        let folder = crate::folders::key(folder);
        let mut parts = folder.split('/').rev().map(str::to_ascii_lowercase);
        crate::folders::within(&folder, &data)
            || folder.split('/').any(|part| part == ".orca")
            // Its `orca` command, in the program's own folder.
            || (parts.next().as_deref() == Some("bin")
                && parts.next().as_deref() == Some("resources")
                && parts.any(|part| part == "orca" || part == "orca.app"))
    };
    environment
        .into_iter()
        .filter_map(|(name, value)| {
            let upper = name.to_ascii_uppercase();
            let is_added = match upper.as_str() {
                "CLAUDE_CONFIG_DIR" | "CODEX_HOME" | "CODEX_SQLITE_HOME" | "GEMINI_HOME" => {
                    is_orcas(Path::new(&value))
                }
                "TERM_PROGRAM" => value.eq_ignore_ascii_case("orca"),
                _ => upper.starts_with("ORCA_"),
            };
            if is_added {
                return None;
            }
            if upper != "PATH" {
                return Some((name, value));
            }
            let kept = std::env::split_paths(&value).filter(|folder| !is_orcas(folder));
            let kept = std::env::join_paths(kept)
                .ok()
                .and_then(|kept| kept.into_string().ok());
            Some((name, kept.unwrap_or(value)))
        })
        .collect()
}

/// Runs one listing command. Only the program itself is ever killed, never what runs beside it.
async fn run(program: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let work = async {
        let mut out = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            stdout
                .take(LIST_LIMIT)
                .read_to_end(&mut out)
                .await
                .map_err(|error| error.to_string())?;
        }
        let status = child.wait().await.map_err(|error| error.to_string())?;
        if status.success() {
            Ok(out)
        } else {
            Err(format!("exit {}", status.code().unwrap_or(-1)))
        }
    };
    tokio::time::timeout(LIST_TIMEOUT, work)
        .await
        .map_err(|_| "no answer".to_owned())?
}

/// The `result` of each listing command that answered.
#[derive(Debug, Default)]
pub(crate) struct Lists {
    pub(crate) version: Option<String>,
    pub(crate) accounts: Option<Value>,
    pub(crate) repos: Option<Value>,
    pub(crate) worktrees: Option<Value>,
    pub(crate) environments: Option<Value>,
    pub(crate) warnings: Vec<String>,
}

pub(crate) async fn lists(program: Option<&Path>) -> Lists {
    let mut lists = Lists::default();
    let Some(program) = program else {
        lists
            .warnings
            .push("The orca program was not found; its databases were read instead.".to_owned());
        return lists;
    };
    async fn result(program: &Path, args: &[&str]) -> Result<Value, String> {
        let out = run(program, args).await?;
        let mut answer: Value = vanish_contracts::json::from_line(&out, &mut String::new())
            .map_err(|error| error.to_string())?;
        if answer["ok"] != true {
            return Err("it reported an error".to_owned());
        }
        Ok(answer["result"].take())
    }
    let (version, accounts, repos, worktrees, environments) = tokio::join!(
        run(program, &["--version"]),
        result(program, &["account", "list", "--json"]),
        result(program, &["repo", "list", "--json"]),
        result(
            program,
            &["worktree", "list", "--limit", "100000", "--json"]
        ),
        result(program, &["environment", "list", "--json"]),
    );
    lists.version = version
        .ok()
        .map(|out| String::from_utf8_lossy(&out).trim().to_owned());
    let mut keep = |name: &str, answer: Result<Value, String>| {
        answer
            .map_err(|error| {
                lists
                    .warnings
                    .push(format!("`orca {name} list` did not answer: {error}."));
            })
            .ok()
    };
    lists.accounts = keep("account", accounts);
    lists.repos = keep("repo", repos);
    lists.worktrees = keep("worktree", worktrees);
    lists.environments = keep("environment", environments);
    lists
}

/// Documents of the active profile's `profile-state.db`, those a scan needs.
fn profile_documents(orca_data: &Path) -> Result<Map<String, Value>, ReadError> {
    let index: Value = vanish_contracts::json::from_str(&std::fs::read_to_string(
        orca_data.join("orca-profile-index.json"),
    )?)?;
    let profile = index["activeProfileId"].as_str().unwrap_or("local-default");
    let copy = copy_database(
        &orca_data
            .join("profiles")
            .join(profile)
            .join("profile-state.db"),
    )?;
    let connection = Connection::open(copy.path())?;
    let mut documents = Map::new();
    for domain in ["repos", "settings", "sshTargets", "worktreeMeta"] {
        let row = connection.query_row(
            "SELECT payload, revision FROM profile_state_documents WHERE domain = ?1",
            [domain],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        );
        let (payload, revision) = match row {
            Ok(row) => row,
            Err(rusqlite::Error::QueryReturnedNoRows) => continue,
            Err(error) => return Err(error.into()),
        };
        let mut value = vanish_contracts::json::from_str(&payload)?;
        // A large map is kept one row per entry while the parts match the document's revision.
        if domain == "worktreeMeta"
            && let Ok(true) = connection.query_row(
                "SELECT legacy_revision = ?1 FROM profile_state_document_parts_meta
                 WHERE domain = 'worktreeMeta'",
                [revision],
                |row| row.get::<_, bool>(0),
            )
        {
            let mut statement = connection.prepare(
                "SELECT part_key, payload FROM profile_state_document_parts
                 WHERE domain = 'worktreeMeta' ORDER BY ordinal",
            )?;
            let mut rows = statement.query([])?;
            let mut map = Map::new();
            while let Some(row) = rows.next()? {
                let path: Vec<String> =
                    vanish_contracts::json::from_str(&row.get::<_, String>(0)?)?;
                if let Some(key) = path.into_iter().next() {
                    map.insert(
                        key,
                        vanish_contracts::json::from_str(&row.get::<_, String>(1)?)?,
                    );
                }
            }
            value = Value::Object(map);
        }
        documents.insert(domain.to_owned(), value);
    }
    Ok(documents)
}

#[derive(Debug)]
pub(crate) struct Session {
    pub(crate) folder: Option<PathBuf>,
    pub(crate) title: Option<String>,
}

fn sessions(orca_data: &Path) -> Result<HashMap<String, Session>, ReadError> {
    let path = orca_data.join("agent-session-domain.db");
    if !path.is_file() {
        return Ok(HashMap::new());
    }
    let copy = copy_database(&path)?;
    let connection = Connection::open(copy.path())?;
    let mut statement = connection.prepare("SELECT record_json FROM agent_session_records")?;
    let mut rows = statement.query([])?;
    let mut out = HashMap::new();
    while let Some(row) = rows.next()? {
        let Ok(record) = vanish_contracts::json::from_str::<Value>(&row.get::<_, String>(0)?)
        else {
            continue;
        };
        if !is_local(&record, "executionHostId") || !is_local(&record, "hostId") {
            continue;
        }
        let provider = match record["provider"].as_str() {
            Some("claude" | "claude-code") => Provider::Claude,
            Some("codex") => Provider::Codex,
            Some("antigravity" | "agy") => Provider::Antigravity,
            None if record["accountHome"]["variable"] == "CLAUDE_CONFIG_DIR" => Provider::Claude,
            None if record["accountHome"]["variable"] == "CODEX_HOME" => Provider::Codex,
            _ => continue,
        };
        let handle = record["providerHandleChain"]
            .as_array()
            .and_then(|chain| chain.last())
            .map(|link| &link["handle"]);
        let id = handle.and_then(|h| {
            ["nativeId", "sessionId", "threadId"]
                .iter()
                .find_map(|k| h[*k].as_str())
        });
        if let Some(id) = id {
            out.insert(
                format!("chat:{}:{id}", provider.as_str()),
                Session {
                    folder: text(&record["accountHome"]["path"]).map(PathBuf::from),
                    title: record["conversationName"]
                        .as_str()
                        .and_then(crate::transcript::title_line),
                },
            );
        }
    }
    Ok(out)
}

#[derive(Debug, Default)]
pub(crate) struct Found {
    pub(crate) accounts: Vec<Account>,
    pub(crate) servers: Vec<Server>,
    pub(crate) projects: Vec<Project>,
    /// Folders Orca once had a worktree in, with their project's key.
    pub(crate) past_worktrees: Vec<(PathBuf, String)>,
    pub(crate) sessions: HashMap<String, Session>,
    pub(crate) left_out: Vec<LeftOut>,
    pub(crate) warnings: Vec<String>,
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn left(found: &mut Found, what: &str, reason: &str) {
    found.left_out.push(LeftOut {
        what: what.to_owned(),
        reason: reason.to_owned(),
    });
}

fn account(
    provider: Provider,
    id: &str,
    label: Option<String>,
    folder: Option<PathBuf>,
    access: Access,
) -> Account {
    Account {
        key: format!("account:{}:{id}", provider.as_str()),
        provider,
        label: label.unwrap_or_else(|| "Default".to_owned()),
        organization: None,
        folder,
        access,
        in_orca_folder: false,
        selected: false,
    }
}

fn accounts(
    found: &mut Found,
    list: Option<&Value>,
    settings: &Value,
    orca_data: &Path,
    home: &Path,
) {
    // Claude: one folder per account, used where it is.
    let claude = list
        .map(|l| &l["claude"])
        .filter(|c| c["accounts"].is_array());
    let managed = claude.map_or_else(
        || array(&settings["claudeManagedAccounts"]),
        |c| array(&c["accounts"]),
    );
    let active = claude
        .map_or(
            &settings["activeClaudeManagedAccountId"],
            |c| &c["activeAccountId"],
        )
        .as_str();
    if home.join(".claude").is_dir() {
        let label = claude.and_then(|c| text(&c["systemDefaultEmail"]));
        let mut default = account(Provider::Claude, "default", label, None, Access::InPlace);
        default.selected = active.is_none();
        found.accounts.push(default);
    }
    for entry in managed {
        let Some(id) = text(&entry["id"]) else {
            continue;
        };
        if entry["managedAuthRuntime"]
            .as_str()
            .is_some_and(|r| r != "host")
        {
            left(
                found,
                "A Claude account kept in WSL",
                "WSL accounts are not supported.",
            );
            continue;
        }
        let folder = text(&entry["home"]).map_or_else(
            || orca_data.join("claude-profiles").join(&id).join("home"),
            PathBuf::from,
        );
        let exists = folder.is_dir();
        let mut one = account(
            Provider::Claude,
            &id,
            text(&entry["email"]),
            exists.then_some(folder),
            if exists {
                Access::InPlace
            } else {
                Access::NeedsSignIn
            },
        );
        one.organization = text(&entry["organizationName"]);
        one.selected = active == Some(id.as_str());
        found.accounts.push(one);
    }

    // Codex: `~/.codex` and the homes of Orca's managed accounts.
    let codex = list
        .map(|l| &l["codex"])
        .filter(|c| c["accounts"].is_array());
    let stored = array(&settings["codexManagedAccounts"]);
    let managed = codex.map_or(stored, |c| array(&c["accounts"]));
    let active = codex
        .map_or(
            &settings["activeCodexManagedAccountId"],
            |c| &c["activeAccountId"],
        )
        .as_str();
    let signed_in = codex
        .and_then(|c| c["systemDefault"]["hasAuth"].as_bool())
        .unwrap_or_else(|| home.join(".codex").is_dir());
    if signed_in {
        let label = codex.and_then(|c| text(&c["systemDefault"]["email"]));
        let mut default = account(Provider::Codex, "default", label, None, Access::InPlace);
        default.selected = active.is_none();
        found.accounts.push(default);
    }
    for entry in managed {
        let Some(id) = text(&entry["id"]) else {
            continue;
        };
        if entry["managedHomeRuntime"]
            .as_str()
            .is_some_and(|r| r != "host")
        {
            left(
                found,
                "A Codex account kept in WSL",
                "WSL accounts are not supported.",
            );
            continue;
        }
        let folder = stored
            .iter()
            .find(|s| s["id"] == entry["id"])
            .and_then(|s| text(&s["managedHomePath"]))
            .map(PathBuf::from)
            .filter(|folder| folder.is_dir());
        let access = if folder.is_some() {
            Access::InPlace
        } else {
            Access::NeedsSignIn
        };
        let mut one = account(Provider::Codex, &id, text(&entry["email"]), folder, access);
        one.selected = active == Some(id.as_str());
        found.accounts.push(one);
    }

    // Antigravity: the sign-in `agy` has now is used in place; the others are in Orca's vault.
    let agy = list.map(|l| &l["antigravity"]);
    let current = agy.and_then(|a| text(&a["currentAccount"]["email"]));
    if home.join(".gemini").is_dir() {
        let mut default = account(
            Provider::Antigravity,
            "default",
            current.clone(),
            None,
            Access::InPlace,
        );
        default.selected = true;
        found.accounts.push(default);
    }
    for entry in agy.map_or(&[][..], |a| array(&a["accounts"])) {
        let (Some(id), email) = (text(&entry["id"]), text(&entry["email"])) else {
            continue;
        };
        let is_current = email.is_some()
            && email.as_deref().map(str::to_lowercase) == current.as_deref().map(str::to_lowercase);
        if !is_current {
            found.accounts.push(account(
                Provider::Antigravity,
                &id,
                email,
                None,
                Access::NeedsSignIn,
            ));
        }
    }

    let data = crate::folders::key(orca_data);
    for account in &mut found.accounts {
        let folder = account.folder.as_deref().map(crate::folders::key);
        account.in_orca_folder =
            folder.is_some_and(|folder| crate::folders::within(&folder, &data));
    }
}

fn is_local(entry: &Value, field: &str) -> bool {
    entry[field].as_str().is_none_or(|host| host == "local")
}

fn projects(
    found: &mut Found,
    repos: Option<&Value>,
    worktrees: Option<&Value>,
    documents: &Map<String, Value>,
) {
    let null = Value::Null;
    let stored = documents.get("repos").unwrap_or(&null);
    let listed_repos = repos
        .and_then(|r| r["repos"].as_array())
        .map_or(&[][..], Vec::as_slice);
    let partial = repos.is_none_or(|r| !r["repos"].is_array() || r["truncated"] == true);
    let entries = listed_repos.iter().chain(
        array(stored)
            .iter()
            .filter(|repo| partial && !listed_repos.iter().any(|entry| entry["id"] == repo["id"])),
    );
    // (repo id, path, name, branch)
    let answer = worktrees.unwrap_or(&null);
    let mut listed: Vec<_> = array(&answer["worktrees"])
        .iter()
        .filter(|w| is_local(w, "hostId"))
        .filter_map(|w| {
            Some((
                text(&w["repoId"])?,
                text(&w["path"])?,
                text(&w["displayName"]),
                text(&w["branch"]),
            ))
        })
        .collect();
    let saved = documents
        .get("worktreeMeta")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, meta)| is_local(meta, "hostId"))
        .filter_map(|(key, meta)| Some((key.split_once("::")?, meta)));
    if !answer["worktrees"].is_array()
        || answer["truncated"] == true
        || !array(&answer["hostScope"]["omittedHostIds"]).is_empty()
    {
        if worktrees.is_some() {
            found
                .warnings
                .push("Orca's worktree list is not complete.".to_owned());
        }
        for ((repo, path), meta) in saved.clone() {
            if !listed
                .iter()
                .any(|(id, name, ..)| id == repo && name == path)
                && Path::new(path).is_dir()
            {
                listed.push((
                    repo.to_owned(),
                    path.to_owned(),
                    text(&meta["displayName"]),
                    None,
                ));
            }
        }
    }
    for repo in entries {
        let (Some(id), Some(path)) = (text(&repo["id"]), text(&repo["path"])) else {
            continue;
        };
        if !is_local(repo, "executionHostId") || !is_local(repo, "hostId") {
            left(
                found,
                "A project on another machine",
                "Only projects on this PC are imported.",
            );
            continue;
        }
        let path = PathBuf::from(path);
        let own = crate::folders::key(&path);
        let worktrees = listed
            .iter()
            .filter(|(repo_id, worktree, ..)| {
                *repo_id == id && crate::folders::key(Path::new(worktree)) != own
            })
            .map(|(_, worktree, name, branch)| {
                let path = PathBuf::from(worktree);
                Worktree {
                    name: name.clone().unwrap_or_else(|| crate::folders::name(&path)),
                    path,
                    branch: branch
                        .as_deref()
                        .map(|b| b.trim_start_matches("refs/heads/").to_owned()),
                }
            })
            .collect();
        let key = crate::folders::project_key(&path);
        found.past_worktrees.extend(
            saved
                .clone()
                .map(|(entry, _)| entry)
                .filter(|(repo_id, _)| *repo_id == id)
                .map(|(_, past)| (PathBuf::from(past), key.clone())),
        );
        found.projects.push(Project {
            key,
            name: text(&repo["displayName"]).unwrap_or_else(|| crate::folders::name(&path)),
            git: repo["kind"].as_str() != Some("folder"),
            hidden: !repo["hiddenAt"].is_null()
                || (repo.get("hiddenAt").is_none()
                    && array(stored)
                        .iter()
                        .any(|r| r["id"] == id && !r["hiddenAt"].is_null())),
            from_chats: false,
            missing: !path.is_dir(),
            worktrees,
            path,
        });
    }
}

fn servers(found: &mut Found, documents: &Map<String, Value>, environments: Option<&Value>) {
    for target in documents.get("sshTargets").map_or(&[][..], array) {
        let Some(host) = text(&target["host"]).or_else(|| text(&target["configHost"])) else {
            continue;
        };
        let config_host = text(&target["configHost"]);
        let user = text(&target["username"]);
        let port = target["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(22);
        let label = text(&target["label"]).unwrap_or_else(|| host.clone());
        if !target["orcadFence"].is_null() {
            left(
                found,
                &format!("Projects and chats on the server {label}"),
                "Orca keeps them on the server itself; import them there.",
            );
        }
        found.servers.push(Server {
            key: format!(
                "server:{}@{}:{port}",
                user.as_deref().unwrap_or_default(),
                config_host.as_deref().unwrap_or(&host)
            ),
            label,
            config_host,
            host,
            port,
            user,
        });
    }
    for environment in environments.map_or(&[][..], |e| array(&e["environments"])) {
        if environment["orcadDeployment"]["sshTargetId"].is_null() {
            left(
                found,
                "A paired remote Orca server",
                "It is not reached over SSH; add it as an SSH server yourself.",
            );
        }
    }
}

/// Everything about Orca itself. Blocks.
pub(crate) fn read(lists: &Lists, orca_data: &Path, home: &Path) -> Found {
    let mut found = Found {
        warnings: lists.warnings.clone(),
        ..Found::default()
    };
    let documents = profile_documents(orca_data).unwrap_or_else(|error| {
        found.warnings.push(format!(
            "Orca's profile database could not be read: {error}."
        ));
        Map::new()
    });
    found.sessions = sessions(orca_data).unwrap_or_else(|error| {
        found
            .warnings
            .push(format!("Orca's chat database could not be read: {error}."));
        HashMap::new()
    });
    if let Some(version) = &lists.version
        && !matches!(version.as_str(), TESTED_ORCA_VERSION | "1.4.320")
    {
        found.warnings.push(format!(
            "Orca {version} is installed; the import was tested with {TESTED_ORCA_VERSION}."
        ));
    }
    let settings = documents.get("settings").cloned().unwrap_or_default();
    accounts(
        &mut found,
        lists.accounts.as_ref(),
        &settings,
        orca_data,
        home,
    );
    projects(
        &mut found,
        lists.repos.as_ref(),
        lists.worktrees.as_ref(),
        &documents,
    );
    servers(&mut found, &documents, lists.environments.as_ref());
    found
}

/// Orca's Codex homes that may hold rollouts, besides `~/.codex`.
pub(crate) fn codex_homes(orca_data: &Path, accounts: &[Account]) -> Vec<PathBuf> {
    accounts
        .iter()
        .filter(|a| a.provider == Provider::Codex)
        .filter_map(|a| a.folder.clone())
        .chain([orca_data.join("codex-runtime-home").join("home")])
        .collect()
}

/// Orca's Antigravity per-chat stores.
pub(crate) fn antigravity_slots(orca_data: &Path, home: &Path) -> Vec<PathBuf> {
    [
        orca_data.join("agy-sessions"),
        home.join(".gemini").join("sessions"),
    ]
    .iter()
    .flat_map(|root| files::entries(root))
    .map(|entry| entry.path())
    .collect()
}

/// Where this user's Orca keeps its data.
pub(crate) fn data_folder(home: &Path) -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map_or_else(|| home.join("AppData/Roaming"), PathBuf::from)
            .join("orca")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map_or_else(|| home.join(".config"), PathBuf::from)
            .join("orca")
    }
}

/// The installed `orca` program. On Linux only `orca-ide`: `orca` there is the screen reader.
pub(crate) fn program() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["orca.exe", "orca.cmd"]
    } else {
        &["orca-ide"]
    };
    let installed = std::env::var_os("LOCALAPPDATA")
        .filter(|_| cfg!(windows))
        .map(|local| PathBuf::from(local).join("Programs/orca/resources/bin"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    installed
        .into_iter()
        .chain(std::env::split_paths(&path))
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn incomplete_lists_keep_stored_local_items_and_hidden_projects() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        let tree = path.join("working tree");
        std::fs::create_dir(&tree).unwrap();
        let mut found = Found::default();
        let settings = json!({"claudeManagedAccounts": [{"id":"saved"}]});
        accounts(
            &mut found,
            Some(&json!({"codex":{}})),
            &settings,
            path,
            path,
        );
        assert_eq!(found.accounts[0].key, "account:claude:saved");
        let mut docs = Map::new();
        docs.insert(
            "repos".into(),
            json!([{"id":"a","path":path,"hiddenAt":10},{"id":"b","path":path.join("b")}]),
        );
        docs.insert(
            "worktreeMeta".into(),
            json!({
                format!("a::{}",tree.display()): {"displayName":"Saved"},
                format!("a::{}",path.join("remote").display()): {"hostId":"remote"}
            }),
        );
        projects(
            &mut found,
            Some(&json!({"repos":[{"id":"a","path":path}],"truncated":true})),
            Some(&json!({"worktrees":[],"truncated":true})),
            &docs,
        );
        assert_eq!(found.projects.len(), 2);
        assert!(found.projects[0].hidden);
        assert_eq!(found.projects[0].worktrees[0].path, tree);
        assert_eq!(found.past_worktrees.len(), 1);
    }

    /// The shapes of `orca account|repo|worktree|environment list --json`, with invented values.
    #[test]
    fn reads_the_listing_commands() {
        let folder = tempfile::tempdir().unwrap();
        let repo = folder.path().join("repo");
        let account = folder.path().join("account");
        std::fs::create_dir_all(folder.path().join(".gemini")).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&account).unwrap();
        let lists = Lists {
            version: Some("9.9.9".to_owned()),
            accounts: Some(json!({
                "claude": {"accounts": [{"id": "a", "email": "a@example.invalid",
                    "managedAuthRuntime": "host", "organizationName": "Org", "home": account}],
                    "activeAccountId": null},
                "codex": {"accounts": [{"id": "c", "email": "c@example.invalid"}],
                    "activeAccountId": "c", "systemDefault": {"hasAuth": false}},
                "antigravity": {"accounts": [
                        {"id": "g1", "email": "Me@example.invalid"},
                        {"id": "g2", "email": "other@example.invalid"}],
                    "currentAccount": {"email": "me@example.invalid"}},
            })),
            repos: Some(json!({"repos": [{"id": "r", "path": repo, "kind": "git"}]})),
            worktrees: Some(json!({"worktrees": [
                    {"repoId": "r", "path": repo, "branch": "refs/heads/main"},
                    {"repoId": "r", "path": repo.join("wt"), "branch": "refs/heads/topic",
                        "displayName": "topic"}],
                "truncated": true})),
            environments: Some(json!({"environments": [{"name": "paired"}]})),
            warnings: Vec::new(),
        };
        let found = read(&lists, &folder.path().join("orca"), folder.path());

        let accounts: Vec<_> = found
            .accounts
            .iter()
            .map(|a| (a.label.as_str(), a.access, a.selected))
            .collect();
        assert_eq!(
            accounts,
            [
                ("a@example.invalid", Access::InPlace, false),
                ("c@example.invalid", Access::NeedsSignIn, true),
                ("me@example.invalid", Access::InPlace, true),
                ("other@example.invalid", Access::NeedsSignIn, false),
            ]
        );
        assert_eq!(found.accounts[0].organization.as_deref(), Some("Org"));
        assert_eq!(found.projects[0].name, "repo");
        assert_eq!(found.projects[0].worktrees.len(), 1);
        assert_eq!(
            found.projects[0].worktrees[0].branch.as_deref(),
            Some("topic")
        );
        assert_eq!(found.left_out.len(), 1);
        for wanted in ["not complete", "9.9.9", "profile database"] {
            assert!(
                found.warnings.iter().any(|w| w.contains(wanted)),
                "{wanted}"
            );
        }
    }
}
