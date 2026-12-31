//! The workflow folder. A file that stops reading keeps its last good version.

mod replace;

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use notify::{RecursiveMode, Watcher as _};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use vanish_contracts as wire;

use super::def::{self, Definition};
use super::{Error, Workflows};
use crate::hook::sha256_hex;

const SETTLE: Duration = Duration::from_millis(300);
const MAX_FILE_BYTES: u64 = 512 * 1024;

pub struct Found {
    pub definition: Arc<Definition>,
    pub source: String,
    pub hash: String,
}

#[derive(Clone)]
struct File {
    name: String,
    source: String,
    good: Option<Arc<Found>>,
    problem: Option<wire::WorkflowDefinitionProblem>,
}

#[derive(Default)]
pub struct Loaded {
    files: Vec<File>,
    problems: Vec<wire::WorkflowDefinitionProblem>,
    revision: u64,
}

impl Loaded {
    fn found(&self) -> impl Iterator<Item = &Arc<Found>> {
        self.files.iter().filter_map(|f| f.good.as_ref())
    }

    pub fn is_empty(&self) -> bool {
        self.found().next().is_none()
    }

    /// The named version, or the newest.
    pub fn find(&self, name: &str, version: Option<u32>) -> Option<&Arc<Found>> {
        self.found()
            .filter(|f| {
                f.definition.name == name && version.is_none_or(|v| f.definition.version == v)
            })
            .max_by_key(|f| f.definition.version)
    }

    /// The newest version of every workflow, in folder order.
    pub fn latest(&self) -> impl Iterator<Item = &Arc<Definition>> {
        self.found()
            .filter(|f| {
                let newest = self.find(&f.definition.name, None);
                newest.is_some_and(|n| n.definition.version == f.definition.version)
            })
            .map(|f| &f.definition)
    }
}

fn problem(
    file: Option<&str>,
    line: Option<usize>,
    message: impl Into<String>,
) -> wire::WorkflowDefinitionProblem {
    wire::WorkflowDefinitionProblem {
        message: message.into(),
        file: file.map(str::to_owned),
        line: line.map(|l| l as f64),
    }
}

fn is_yaml(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"))
}

fn is_file_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
        && is_yaml(name)
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn read(path: &Path) -> std::io::Result<String> {
    if std::fs::metadata(path)?.len() > MAX_FILE_BYTES {
        return Err(std::io::Error::other("the file is larger than 512 KiB"));
    }
    std::fs::read_to_string(path)
}

/// False if the path no longer has the version the user saw.
fn save(path: &Path, source: &str, expected: Option<&str>) -> std::io::Result<bool> {
    use std::io::ErrorKind;

    let folder = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let mut file = tempfile::Builder::new()
        .prefix(".saving-")
        .tempfile_in(folder)?;
    file.write_all(source.as_bytes())?;
    file.as_file().sync_all()?;

    // Compare as late as possible. The watcher may not have seen an outside edit yet.
    match read(path) {
        Ok(current) if current == source => return Ok(true), // Lost reply.
        Ok(current) if Some(current.as_str()) == expected => {
            return replace::checked(path, file, &current, source);
        }
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if expected.is_some() {
                return Ok(false);
            }
            if let Err(e) = file.persist_noclobber(path) {
                if e.error.kind() == ErrorKind::AlreadyExists {
                    return Ok(false);
                }
                return Err(e.error);
            }
        }
        Err(e) => return Err(e),
    }
    Ok(true)
}

/// The files of the folder, or the one file, by name.
fn list(
    directory: &Path,
    problems: &mut Vec<wire::WorkflowDefinitionProblem>,
) -> Vec<(String, PathBuf)> {
    let named = |path: PathBuf| {
        let name = path.file_name()?.to_str()?.to_owned();
        Some((name, path))
    };
    if directory.is_file() {
        return named(directory.to_owned()).into_iter().collect();
    }
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            let message = format!("The workflows folder cannot be read: {error}");
            problems.push(problem(None, None, message));
            return Vec::new();
        }
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .filter_map(|entry| named(entry.ok()?.path()))
        .filter(|(name, path)| !name.starts_with('.') && path.is_file())
        .collect();
    files.sort();
    files.retain(|(name, _)| {
        if is_yaml(name) && !is_file_name(name) {
            let message = "It is not loaded. Name the file with letters, digits, dashes, \
                 underscores and dots, ending in .yaml: for example release.yaml.";
            problems.push(problem(Some(name), None, message));
        }
        is_file_name(name)
    });
    files
}

fn load(directory: &Path, before: &Loaded) -> Loaded {
    let mut problems = Vec::new();
    let previous: HashMap<&str, &File> =
        before.files.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut files: Vec<File> = list(directory, &mut problems)
        .into_iter()
        .map(|(name, path)| {
            let old = previous.get(name.as_str()).copied();
            let kept = old.and_then(|o| o.good.clone());
            let (source, parsed) = match read(&path) {
                Ok(source) => {
                    let parsed = match &kept {
                        Some(found) if found.source == source => Ok(Arc::clone(found)),
                        _ => def::parse(&source, stem(&name))
                            .map(|definition| {
                                Arc::new(Found {
                                    definition: Arc::new(definition),
                                    hash: sha256_hex(&source),
                                    source: source.clone(),
                                })
                            })
                            .map_err(|e| problem(Some(&name), Some(e.pos.line), e.to_string())),
                    };
                    (source, parsed)
                }
                Err(error) => {
                    let message = format!("It cannot be read: {error}");
                    (String::new(), Err(problem(Some(&name), None, message)))
                }
            };
            let (good, problem) = match parsed {
                Ok(found) => (Some(found), None),
                Err(problem) => (kept, Some(problem)),
            };
            File {
                name,
                source,
                good,
                problem,
            }
        })
        .collect();
    // A name and version are one body. The file that had them keeps them.
    let mut owners: HashMap<(String, u32), String> = HashMap::new();
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&i| {
        let file = &files[i];
        let had = previous.get(file.name.as_str()).is_some_and(|old| {
            let key = |f: &Found| (f.definition.name.clone(), f.definition.version);
            old.good.as_deref().map(key) == file.good.as_deref().map(key)
        });
        !had
    });
    for i in order {
        let Some(file) = files.get_mut(i) else {
            continue;
        };
        let Some(found) = &file.good else { continue };
        let key = (found.definition.name.clone(), found.definition.version);
        if let Some(first) = owners.get(&key) {
            let message = format!(
                "{}@{} is defined twice, in {first} and {}. A workflow's name and version name \
                 one body.",
                key.0, key.1, file.name
            );
            file.problem = Some(problem(Some(&file.name), None, message));
            file.good = None;
        } else {
            owners.insert(key, file.name.clone());
        }
    }
    let same = problems == before.problems
        && files.len() == before.files.len()
        && files
            .iter()
            .zip(&before.files)
            .all(|(a, b)| a.name == b.name && a.source == b.source && a.problem == b.problem);
    Loaded {
        files,
        problems,
        revision: before.revision + u64::from(!same),
    }
}

/// Watches the workflow folder for as long as it is kept.
pub struct FileWatch {
    _watcher: notify::RecommendedWatcher,
    task: AbortHandle,
}

impl Drop for FileWatch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Workflows {
    pub(super) fn folder(&self) -> PathBuf {
        let configured = &self.inner.config.directory;
        match configured.parent() {
            Some(parent) if configured.is_file() => parent.to_owned(),
            _ => configured.clone(),
        }
    }

    /// Reads the folder again.
    pub async fn reload(&self) -> Result<(), Error> {
        let _gate = self.inner.gate.lock().await;
        self.reload_locked().await
    }

    async fn reload_locked(&self) -> Result<(), Error> {
        let directory = self.inner.config.directory.clone();
        let before = self.loaded();
        let previous = Arc::clone(&before);
        let loaded = tokio::task::spawn_blocking(move || load(&directory, &previous))
            .await
            .map_err(|e| Error::Data(e.to_string()))?;
        if loaded.revision == before.revision && before.revision != 0 {
            return Ok(());
        }
        // A trigger that is gone is forgotten, so putting it back starts it fresh.
        let kept: Vec<String> = loaded
            .latest()
            .flat_map(|d| {
                d.triggers
                    .iter()
                    .filter_map(|t| super::timer::state_id(d, t))
            })
            .collect();
        let errors = loaded.files.iter().any(|f| f.problem.is_some());
        *self
            .inner
            .loaded
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(loaded);
        if !errors {
            let kept = super::store::encode(&kept)?;
            self.write(move |tx| {
                tx.prepare_cached(
                    "DELETE FROM workflow_triggers
                     WHERE id NOT IN (SELECT value FROM json_each(?1))",
                )?
                .execute([kept])?;
                Ok(())
            })
            .await?;
        }
        self.changed();
        Ok(())
    }

    /// Loads files as they are saved.
    pub fn watch_files(&self) -> Result<FileWatch, Error> {
        let configured = self.inner.config.directory.clone();
        let (events, mut saved) = mpsc::channel::<()>(1);
        let target = configured.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                // A full channel means a reload is already due.
                let ours = event.is_ok_and(|e| {
                    !e.kind.is_access() && e.paths.iter().any(|p| p.starts_with(&target))
                });
                if ours {
                    let _ = events.try_send(());
                }
            })
            .map_err(|e| Error::Data(e.to_string()))?;
        // The parent too, for a folder that does not exist yet.
        let parent = configured.parent().map(Path::to_owned);
        for path in [Some(configured), parent].into_iter().flatten() {
            if path.is_dir()
                && let Err(error) = watcher.watch(&path, RecursiveMode::NonRecursive)
            {
                tracing::warn!(%error, "cannot watch the workflow folder");
            }
        }
        let workflows = self.clone();
        let task = tokio::spawn(async move {
            while saved.recv().await.is_some() {
                // Until the folder has been quiet for a moment.
                while tokio::time::timeout(SETTLE, saved.recv())
                    .await
                    .is_ok_and(|more| more.is_some())
                {}
                if let Err(error) = workflows.reload().await {
                    tracing::warn!(%error, "could not load the workflow files");
                }
            }
        });
        Ok(FileWatch {
            _watcher: watcher,
            task: task.abort_handle(),
        })
    }

    #[must_use]
    pub fn definitions(&self) -> wire::WorkflowDefinitionFiles {
        let loaded = self.loaded();
        let configured = &self.inner.config.directory;
        wire::WorkflowDefinitionFiles {
            directory: self.folder().display().to_string(),
            single: configured.is_file(),
            files: loaded
                .files
                .iter()
                .map(|file| wire::WorkflowDefinitionFile {
                    name: file.name.clone(),
                    source: file.source.clone(),
                    workflows: file
                        .good
                        .iter()
                        .map(|f| f.definition.name.clone())
                        .collect(),
                    problems: file.problem.iter().cloned().collect(),
                })
                .collect(),
            problems: loaded.problems.clone(),
            revision: loaded.revision as f64,
            problem: summary(&loaded),
        }
    }

    #[must_use]
    pub fn definition_state(&self) -> wire::WorkflowDefinitionState {
        let loaded = self.loaded();
        wire::WorkflowDefinitionState {
            revision: loaded.revision as f64,
            problem: summary(&loaded),
        }
    }

    fn file_path(&self, name: &str) -> Result<PathBuf, wire::WorkflowDefinitionProblem> {
        let configured = &self.inner.config.directory;
        if !is_file_name(name) {
            let message = "Name the file with letters, digits, dashes, underscores and dots, \
                 ending in .yaml: for example release.yaml.";
            return Err(problem(Some(name), None, message));
        }
        if !configured.is_file() {
            return Ok(configured.join(name));
        }
        if configured.file_name().is_some_and(|f| f == name) {
            Ok(configured.clone())
        } else {
            let message = "This server is configured with a single workflow file.";
            Err(problem(Some(name), None, message))
        }
    }

    /// Checks a file and, if it reads, writes and loads it.
    pub async fn save_definition(
        &self,
        input: wire::WorkflowDefinitionSaveInput,
    ) -> Result<wire::WorkflowDefinitionChangeResult, Error> {
        let refused = |problem| {
            Ok(wire::WorkflowDefinitionChangeResult {
                changed: false,
                problems: vec![problem],
            })
        };
        let path = match self.file_path(&input.name) {
            Ok(path) => path,
            Err(problem) => return refused(problem),
        };
        if input.source.len() as u64 > MAX_FILE_BYTES {
            return refused(problem(
                Some(&input.name),
                None,
                "The file is larger than 512 KiB.",
            ));
        }
        let definition = match def::parse(&input.source, stem(&input.name)) {
            Ok(definition) => definition,
            Err(e) => {
                return refused(problem(Some(&input.name), Some(e.pos.line), e.to_string()));
            }
        };
        let _gate = self.inner.gate.lock().await;
        let loaded = self.loaded();
        let taken = loaded.files.iter().find(|file| {
            file.name != input.name
                && file.good.as_ref().is_some_and(|f| {
                    f.definition.name == definition.name
                        && f.definition.version == definition.version
                })
        });
        if let Some(other) = taken {
            let message = format!(
                "{}@{} is defined twice, in {} and {}. A workflow's name and version name one body.",
                definition.name, definition.version, other.name, input.name
            );
            return refused(problem(Some(&input.name), None, message));
        }
        let written = tokio::task::spawn_blocking(move || {
            save(&path, &input.source, input.if_source.as_deref())
        })
        .await
        .map_err(|e| Error::Data(e.to_string()))?
        .map_err(|e| Error::Invalid(format!("The file cannot be saved: {e}")))?;
        self.reload_locked().await?;
        if !written {
            return refused(problem(
                Some(&input.name),
                None,
                "The file changed on disk. Review the current version before saving again.",
            ));
        }
        Ok(wire::WorkflowDefinitionChangeResult {
            changed: true,
            problems: Vec::new(),
        })
    }

    pub async fn delete_definition(
        &self,
        input: wire::WorkflowDefinitionDeleteInput,
    ) -> Result<wire::WorkflowDefinitionChangeResult, Error> {
        let path = match self.file_path(&input.name) {
            Ok(path) => path,
            Err(problem) => {
                return Ok(wire::WorkflowDefinitionChangeResult {
                    changed: false,
                    problems: vec![problem],
                });
            }
        };
        let _gate = self.inner.gate.lock().await;
        let changed = match tokio::fs::remove_file(&path).await {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(Error::Invalid(format!("The file cannot be deleted: {e}"))),
        };
        self.reload_locked().await?;
        Ok(wire::WorkflowDefinitionChangeResult {
            changed,
            problems: Vec::new(),
        })
    }
}

/// Every problem in one text.
fn summary(loaded: &Loaded) -> Option<String> {
    let all: Vec<String> = loaded
        .problems
        .iter()
        .chain(loaded.files.iter().filter_map(|f| f.problem.as_ref()))
        .map(|p| match &p.file {
            Some(file) => format!("{file}: {}", p.message),
            None => p.message.clone(),
        })
        .collect();
    (!all.is_empty()).then(|| all.join("\n"))
}
