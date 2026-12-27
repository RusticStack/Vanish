//! The skills Antigravity finds for an account and a folder.

use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use serde_json::Value;
use vanish_contracts::ServerProviderSkill;

use super::frontmatter::{fields, quote_colons};
use super::{resolve, tidy};
use crate::version;

const MAX_SKILL: u64 = 1_000_000;
const MAX_BYTES: u64 = 8_000_000;
const MAX_ENTRIES: usize = 10_000;
const MAX_INHERITED: usize = 10;
// The first one present counts, and a broken one turns the plugin off.
const MANIFESTS: [&str; 3] = [
    ".antigravity-plugin/plugin.json",
    ".gemini-plugin/plugin.json",
    "plugin.json",
];

#[derive(Debug, thiserror::Error)]
pub(crate) enum ScanError {
    #[error("Antigravity skill discovery exceeded its scan limit at '{}'.", .0.display())]
    TooMuch(PathBuf),
    #[error("Antigravity could not read skills at '{}'.", path.display())]
    Unreadable { path: PathBuf, source: io::Error },
}

/// Where the skills of an account come from.
#[derive(Debug, Clone)]
pub(crate) struct Sources {
    pub home: PathBuf,
    /// The account's folder, where agy loads plugins from.
    pub profile: PathBuf,
    /// Whether this agy (1.5.30 and later) expands `~` in the user's skills.json.
    pub expands_home: bool,
}

/// A missing file is none; one that cannot be read must not look like it.
fn present<T>(read: io::Result<T>, path: &Path) -> Result<Option<T>, ScanError> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(error)
            if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
                // A link to itself leads nowhere either (ELOOP).
                || cfg!(target_os = "linux") && error.raw_os_error() == Some(40) =>
        {
            Ok(None)
        }
        Err(source) => Err(ScanError::Unreadable {
            path: path.to_owned(),
            source,
        }),
    }
}

fn stat(path: &Path) -> Result<Option<Metadata>, ScanError> {
    present(std::fs::metadata(path), path)
}

#[derive(Clone, Default)]
struct Filter {
    only: Vec<Vec<String>>,
    without: Vec<String>,
}

impl Filter {
    fn allows(&self, path: &Path) -> bool {
        let Some(name) = path.file_name().map(|name| name.to_string_lossy()) else {
            return false;
        };
        self.only
            .iter()
            .all(|group| group.iter().any(|entry| *entry == name))
            && !self.without.iter().any(|entry| *entry == name)
    }

    fn is_empty(&self) -> bool {
        self.only.is_empty() && self.without.is_empty()
    }

    fn narrowed(&self, entry: &Entry) -> Self {
        let mut filter = self.clone();
        if !entry.only.is_empty() {
            filter.only.push(entry.only.clone());
        }
        filter.without.extend(entry.without.iter().cloned());
        filter
    }
}

/// One line of a skills.json.
struct Entry {
    path: String,
    only: Vec<String>,
    without: Vec<String>,
}

fn names(value: Option<&Value>) -> Option<Vec<String>> {
    match value {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(value) => value
            .as_array()?
            .iter()
            .map(|name| name.as_str().map(str::to_owned))
            .collect(),
    }
}

fn entries(config: &Value, name: &str) -> Option<Vec<Entry>> {
    match config.get(name) {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(entries) => entries
            .as_array()?
            .iter()
            .map(|entry| {
                Some(Entry {
                    path: entry["path"].as_str()?.to_owned(),
                    only: names(entry.get("include_only"))?,
                    without: names(entry.get("exclude"))?,
                })
            })
            .collect(),
    }
}

/// In the order agy walks them: by the name as a URL writes it.
fn url_name(name: &str) -> String {
    let mut url = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~;/:@&=+$,".contains(&byte) {
            url.push(char::from(byte));
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    url
}

fn configured_path(path: &str, base: &Path, home: Option<&Path>) -> PathBuf {
    let rest = path.strip_prefix('~');
    match (rest, home) {
        (Some(""), Some(home)) => home.to_owned(),
        (Some(rest), Some(home))
            if rest.starts_with('/') || (cfg!(windows) && rest.starts_with('\\')) =>
        {
            tidy(&home.join(&rest[1..]))
        }
        _ => resolve(base, path),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Folder,
    /// agy takes the automatic roots of a project as collections, never as one skill.
    ProjectRoot,
    Child,
    /// Named by a config or a manifest; may be the skill file itself.
    Named,
}

struct Scan {
    bytes: u64,
    entries: usize,
    skills: Vec<ServerProviderSkill>,
    found: HashSet<String>,
    visited: HashSet<PathBuf>,
}

struct Place<'a> {
    scope: &'a str,
    plugin: Option<&'a str>,
}

impl Scan {
    fn small_file(&mut self, path: &Path) -> Result<Option<Vec<u8>>, ScanError> {
        let Some(info) = stat(path)?.filter(Metadata::is_file) else {
            return Ok(None);
        };
        if info.len() > MAX_SKILL.min(self.bytes) {
            return Err(ScanError::TooMuch(path.to_owned()));
        }
        let read = present(std::fs::read(path), path)?;
        self.bytes = self
            .bytes
            .saturating_sub(read.as_ref().map_or(0, |read| read.len() as u64));
        Ok(read)
    }

    /// Reads up to the end of the head, so that long skills do not use up the limit.
    fn head(&mut self, path: &Path) -> Result<Option<String>, ScanError> {
        if !stat(path)?.is_some_and(|info| info.is_file()) {
            return Ok(None);
        }
        let limit = MAX_SKILL.min(self.bytes);
        let Some(file) = present(std::fs::File::open(path), path)? else {
            return Ok(None);
        };
        let mut file = BufReader::with_capacity(1024, file.take(limit + 1));
        let mut head = Vec::new();
        let mut end = None;
        while end.is_none() {
            let read = file.read_until(b'-', &mut head);
            if present(read, path)?.is_none_or(|read| read == 0) {
                break;
            }
            if head.ends_with(b"---") {
                let first = head.windows(3).position(|dashes| dashes == b"---");
                end = first.filter(|first| first + 6 <= head.len());
            }
        }
        self.bytes = self.bytes.saturating_sub(head.len() as u64);
        if head.len() as u64 > limit {
            return Err(ScanError::TooMuch(path.to_owned()));
        }
        Ok(Some(String::from_utf8_lossy(&head).into_owned()))
    }

    fn add(&mut self, path: &Path, place: &Place<'_>) -> Result<(), ScanError> {
        let Some(file) = path.file_name().and_then(|name| name.to_str()) else {
            return Ok(());
        };
        let Some(stem) = file
            .strip_suffix(".md")
            .filter(|stem| stem.eq_ignore_ascii_case("skill"))
        else {
            return Ok(());
        };
        let Some(head) = self.head(path)? else {
            return Ok(());
        };
        let Some((name, description)) = described(&head, stem) else {
            return Ok(());
        };
        if !self.found.insert(name.clone()) {
            return Ok(());
        }
        self.skills.push(ServerProviderSkill {
            display_name: place.plugin.map(|plugin| format!("{plugin}:{name}")),
            name,
            description,
            path: path.to_string_lossy().into_owned(),
            scope: Some(place.scope.to_owned()),
            enabled: true,
            short_description: None,
            user_invocation_only: None,
            user_invocable: None,
        });
        Ok(())
    }

    fn folder(
        &mut self,
        path: &Path,
        mode: Mode,
        filter: &Filter,
        place: &Place<'_>,
    ) -> Result<(), ScanError> {
        let Some(info) = stat(path)? else {
            return Ok(());
        };
        if info.is_file() && mode == Mode::Named {
            let Some(left) = self.entries.checked_sub(1) else {
                return Err(ScanError::TooMuch(path.to_owned()));
            };
            self.entries = left;
            if path.parent().is_some_and(|folder| filter.allows(folder)) {
                self.add(path, place)?;
            }
            return Ok(());
        }
        if !info.is_dir() {
            return Ok(());
        }
        if place.plugin.is_none() && matches!(mode, Mode::Folder | Mode::Named) {
            let path = tidy(path);
            if self.visited.contains(&path) {
                return Ok(());
            }
            if filter.is_empty() {
                self.visited.insert(path);
            }
        }
        let Some(read) = present(std::fs::read_dir(path), path)? else {
            return Ok(());
        };
        let mut children = Vec::new();
        for entry in read {
            let Some(entry) = present(entry, path)? else {
                continue;
            };
            let Some(left) = self.entries.checked_sub(1) else {
                return Err(ScanError::TooMuch(path.to_owned()));
            };
            self.entries = left;
            let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
            children.push((entry.file_name().to_string_lossy().into_owned(), is_file));
        }
        children.sort_unstable();
        let own = children
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("skill.md"));
        if let Some((own, _)) = own.filter(|_| mode != Mode::ProjectRoot) {
            if filter.allows(path) {
                self.add(&path.join(own), place)?;
            }
            return Ok(());
        }
        if mode == Mode::Child {
            return Ok(());
        }
        children.retain(|(name, is_file)| !is_file && filter.allows(Path::new(name)));
        children.sort_by_cached_key(|(name, _)| url_name(name));
        for (name, _) in children {
            self.folder(&path.join(name), Mode::Child, &Filter::default(), place)?;
        }
        Ok(())
    }

    fn config(
        &mut self,
        path: &Path,
        base: &Path,
        home: Option<&Path>,
        scope: &str,
        filter: &Filter,
        above: &[PathBuf],
    ) -> Result<(), ScanError> {
        let path = tidy(path);
        if above.len() > MAX_INHERITED || above.contains(&path) {
            return Ok(());
        }
        let Some(read) = self.small_file(&path)? else {
            return Ok(());
        };
        let Ok(config) = serde_json::from_slice::<Value>(&read) else {
            return Ok(());
        };
        let (Some(inherited), Some(own), true) = (
            entries(&config, "inherits"),
            entries(&config, "entries"),
            config.is_object(),
        ) else {
            return Ok(());
        };
        let above: Vec<_> = above.iter().cloned().chain([path]).collect();
        for entry in inherited {
            let path = configured_path(&entry.path, base, home);
            let base = path.parent().unwrap_or(&path).to_owned();
            self.config(&path, &base, home, scope, &filter.narrowed(&entry), &above)?;
        }
        for entry in own {
            let path = configured_path(&entry.path, base, home);
            let place = Place {
                scope,
                plugin: None,
            };
            self.folder(&path, Mode::Named, &filter.narrowed(&entry), &place)?;
        }
        Ok(())
    }

    /// What a plugin's manifest adds to its `skills` folder; none when agy skips the plugin.
    fn plugin(
        &mut self,
        plugin: &Path,
        on: Option<bool>,
    ) -> Result<Option<Vec<PathBuf>>, ScanError> {
        for name in MANIFESTS {
            let path = plugin.join(name);
            if !stat(&path)?.is_some_and(|info| info.is_file()) {
                continue;
            }
            let Some(read) = self.small_file(&path)? else {
                return Ok(None);
            };
            let read = read.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&read);
            let Ok(Value::Object(manifest)) = serde_json::from_slice(read) else {
                return Ok(None);
            };
            let off = match manifest.get("disabled") {
                None => false,
                Some(Value::Bool(off)) => *off,
                Some(_) => return Ok(None),
            };
            let skills = match manifest.get("skills") {
                Some(Value::String(one)) => Some(vec![one.clone()]),
                many => names(many),
            };
            let Some(skills) = skills else {
                return Ok(None);
            };
            if off && on != Some(true) {
                return Ok(None);
            }
            let schema = manifest
                .get("$schema")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if schema.starts_with("https://agent-plugins.org/schemas/") {
                return Ok(Some(Vec::new()));
            }
            return Ok(Some(
                skills.iter().map(|skill| resolve(plugin, skill)).collect(),
            ));
        }
        Ok(None)
    }

    fn plugins(&mut self, config: &Path) -> Result<(), ScanError> {
        let folder = config.join("plugins");
        let Some(read) = present(std::fs::read_dir(&folder), &folder)? else {
            return Ok(());
        };
        let mut plugins: Vec<String> = read
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        plugins.sort_unstable();
        if plugins.is_empty() {
            return Ok(());
        }
        let path = config.join("config.json");
        let chosen = match stat(&path)?.filter(Metadata::is_file) {
            Some(info) if info.len() > MAX_SKILL => return Err(ScanError::TooMuch(path)),
            Some(_) => present(std::fs::read(&path), &path)?,
            None => None,
        };
        let chosen = chosen
            .and_then(|read| serde_json::from_slice::<Value>(&read).ok())
            .and_then(|config| choices(&config))
            .unwrap_or_default();
        for plugin in plugins {
            let on = chosen.get(&plugin).copied().flatten();
            let path = folder.join(&plugin);
            if on == Some(false) || !stat(&path)?.is_some_and(|info| info.is_dir()) {
                continue;
            }
            let Some(named) = self.plugin(&path, on)? else {
                continue;
            };
            let place = Place {
                scope: "user",
                plugin: Some(&plugin),
            };
            self.folder(
                &path.join("skills"),
                Mode::Folder,
                &Filter::default(),
                &place,
            )?;
            for path in named {
                self.folder(&path, Mode::Named, &Filter::default(), &place)?;
            }
        }
        Ok(())
    }
}

/// Which plugins the user turned on or off. One invalid entry makes agy ignore all.
fn choices(config: &Value) -> Option<HashMap<String, Option<bool>>> {
    let Some(plugins) = config.as_object()?.get("plugins") else {
        return Some(HashMap::new());
    };
    plugins
        .as_object()?
        .iter()
        .map(|(name, choice)| match choice.as_object()?.get("enabled") {
            None => Some((name.clone(), None)),
            Some(on) => Some((name.clone(), Some(on.as_bool()?))),
        })
        .collect()
}

/// Name and description of the head of a skill file.
fn described(contents: &str, stem: &str) -> Option<(String, Option<String>)> {
    let head = contents.split_once("---")?.1.split_once("---")?.0.trim();
    let fields = fields(head, false)
        .or_else(|()| fields(&quote_colons(head), false))
        .ok()?
        .unwrap_or_default();
    let written = |name: &str| fields.get(name).map_or(Ok(None), |field| field.written());
    let (name, description) = (written("name").ok()?, written("description").ok()?);
    let name = name.filter(|name| !name.is_empty()).unwrap_or(stem);
    if name != name.trim() {
        return None;
    }
    let description = description.map(str::trim).filter(|text| !text.is_empty());
    Some((name.to_owned(), description.map(str::to_owned)))
}

/// A folder of the account that is empty or a link stands for the user's own.
fn user_roots(own: PathBuf, shared: PathBuf) -> Result<Vec<PathBuf>, ScanError> {
    let Some(info) = present(std::fs::symlink_metadata(&own), &own)? else {
        return Ok(vec![shared]);
    };
    if info.is_symlink() {
        let target = present(std::fs::read_link(&own), &own)?;
        let target = target.map(|target| resolve(own.parent().unwrap_or(&own), target));
        return Ok(match target.filter(|target| *target != shared) {
            Some(target) => vec![target, shared],
            None => vec![shared],
        });
    }
    let has_some = info.is_dir()
        && present(std::fs::read_dir(&own), &own)?
            .is_some_and(|mut entries| entries.next().is_some());
    Ok(vec![if has_some { own } else { shared }])
}

impl Sources {
    /// The skills for a folder, by name. The first of a name wins. Reads the disk.
    pub(crate) fn skills(&self, cwd: &Path) -> Result<Vec<ServerProviderSkill>, ScanError> {
        let mut scan = Scan {
            bytes: MAX_BYTES,
            entries: MAX_ENTRIES,
            skills: Vec::new(),
            found: HashSet::new(),
            visited: HashSet::new(),
        };
        let gemini = self.home.join(".gemini");
        let all = Filter::default();
        let (user, project) = (
            Place {
                scope: "user",
                plugin: None,
            },
            Place {
                scope: "project",
                plugin: None,
            },
        );
        let own = |folder: &str| {
            user_roots(
                self.profile.join(folder).join("skills"),
                gemini.join(folder).join("skills"),
            )
        };
        for root in own("config")? {
            scan.folder(&root, Mode::Folder, &all, &user)?;
        }
        scan.folder(
            &cwd.join(".gemini").join("skills"),
            Mode::Folder,
            &all,
            &project,
        )?;
        for root in own("antigravity-cli")?.into_iter().chain(own("")?) {
            scan.folder(&root, Mode::Folder, &all, &user)?;
        }
        for folder in [".agents", ".agent"] {
            let root = cwd.join(folder).join("skills");
            scan.folder(&root, Mode::ProjectRoot, &all, &project)?;
        }
        for folder in [".agents", ".agent"] {
            let config = cwd.join(folder).join("skills.json");
            scan.config(&config, cwd, None, "project", &all, &[])?;
        }
        let home = self.expands_home.then_some(self.home.as_path());
        for base in [self.profile.join("config"), gemini.join("config")] {
            scan.config(&base.join("skills.json"), &base, home, "user", &all, &[])?;
        }
        scan.plugins(&self.profile.join("config"))?;
        let every_agent = self.home.join(".agents").join("skills");
        scan.folder(&every_agent, Mode::Folder, &all, &user)?;
        // The program's own skills come last: a user's of the same name wins. They are optional.
        let own = ["antigravity-acp", "builtin", "skills"]
            .iter()
            .collect::<PathBuf>();
        let system = Place {
            scope: "system",
            plugin: None,
        };
        if let Err(error) = scan.folder(&self.profile.join(own), Mode::Folder, &all, &system) {
            tracing::debug!(%error, "left out the skills of the program");
        }
        let mut skills = scan.skills;
        skills.sort_by(|left, right| version::alphabetical(&left.name, &right.name));
        Ok(skills)
    }
}
