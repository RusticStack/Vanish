//! The skills Claude Code finds for an account and a folder: managed, of the user, of the project,
//! of plugins, and those synced from claude.ai. Replaces `ClaudeSkills.ts`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use vanish_contracts::ServerProviderSkill;
use vanish_settings::files::parse_lenient;

use super::frontmatter::{self, Fields};
use super::{json, resolve, text, tidy};
use crate::claude::launch;
use crate::env::{self, Env};
use crate::{regex, version};

regex!(HEAD, r"(?s)\A---\r?\n(.*?)\r?\n---(?:\r?\n|\z)");
regex!(
    ACCOUNT,
    r"(?i)^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$"
);
// What the composer recognizes as a skill after its sign.
regex!(MENTION, r"^[a-zA-Z0-9][a-zA-Z0-9_-]*(?::[a-zA-Z0-9_-]+)*$");
regex!(NOT_NAME, r"[^a-zA-Z0-9_-]");
regex!(NOT_FOLDER, r#"[<>:"|?*\\/]"#);

const SYNCED: &str = "anthropic-skills";

/// Where the skills of an account come from.
#[derive(Debug, Clone)]
pub(crate) struct Sources {
    /// The account's own folder; without one Claude Code uses its usual one.
    pub folder: Option<PathBuf>,
    pub launch_args: String,
    pub env: Env,
}

struct Root {
    directory: PathBuf,
    scope: &'static str,
    prefix: Option<String>,
    synced: bool,
}

impl Root {
    fn plain(directory: PathBuf, scope: &'static str) -> Self {
        Self {
            directory,
            scope,
            prefix: None,
            synced: false,
        }
    }

    fn plugin(directory: PathBuf, scope: &'static str, prefix: &str) -> Self {
        Self {
            directory,
            scope,
            prefix: Some(prefix.to_owned()),
            synced: false,
        }
    }
}

#[derive(Default)]
struct Rules {
    overrides: HashMap<String, (bool, bool)>,
    plugins: HashMap<String, bool>,
    managed_plugins: HashSet<String>,
    hides_synced_plugins: bool,
    hides_synced_skills: bool,
}

/// A variable of the `env` in Claude Code's settings. A file where one of the known ones is not
/// text counts as without any.
pub(crate) fn variable<'a>(settings: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    let env = settings.get("env")?.as_object()?;
    [
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_PLUGIN_DIRS",
    ]
    .iter()
    .all(|name| env.get(*name).is_none_or(Value::is_string))
    .then(|| env.get(name))
    .flatten()
}

fn managed_folder(env: &Env) -> Option<PathBuf> {
    if !cfg!(windows) {
        return Some(PathBuf::from("/etc/claude-code"));
    }
    let programs = env::get(env, "ProgramFiles")
        .map(str::trim)
        .filter(|path| !path.is_empty())?;
    Some(Path::new(programs).join("ClaudeCode"))
}

fn managed_settings(env: &Env) -> Vec<PathBuf> {
    let data = env::get(env, "ProgramData")
        .map(str::trim)
        .filter(|path| cfg!(windows) && !path.is_empty())
        .map(|path| Path::new(path).join("ClaudeCode"));
    data.into_iter()
        .chain(managed_folder(env))
        .map(|folder| folder.join("managed-settings.json"))
        .collect()
}

fn repository(folder: &Path) -> Option<&Path> {
    folder
        .ancestors()
        .find(|folder| folder.join(".git").exists())
}

/// The repository plugin records belong to: linked worktrees share the one of their main folder.
fn plugin_repository(folder: &Path) -> Option<PathBuf> {
    let root = repository(folder)?;
    let main = || {
        let link = text(&root.join(".git"))?;
        let target = link
            .strip_prefix("gitdir: ")?
            .trim_end_matches(['\r', '\n']);
        let git = resolve(root, Some(target).filter(|target| !target.is_empty())?);
        let named = |file: &str| {
            let text = text(&git.join(file))?;
            Some(resolve(
                &git,
                Some(text.trim()).filter(|text| !text.is_empty())?,
            ))
        };
        let (common, back) = (named("commondir")?, named("gitdir")?);
        let same = back.canonicalize().ok()? == root.join(".git").canonicalize().ok()?;
        if !same || git.parent() != Some(&common.join("worktrees")) {
            return None;
        }
        if common.file_name().is_some_and(|name| name == ".git") {
            common.parent().map(Path::to_owned)
        } else {
            Some(common)
        }
    };
    Some(main().unwrap_or_else(|| root.to_owned()))
}

fn plugin_key(name: &str) -> String {
    name.to_lowercase()
}

type Settings = Map<String, Value>;

fn read_settings(path: &Path) -> Option<Settings> {
    match parse_lenient(&text(path)?) {
        Ok(Value::Object(settings)) => Some(settings),
        _ => None,
    }
}

type Overrides = Vec<(String, (bool, bool))>;

/// The skill part of one settings file. One invalid value makes Claude Code drop all of it.
fn skill_settings(settings: &Map<String, Value>) -> Option<(Overrides, Map<String, Value>)> {
    let map = |name: &str| match settings.get(name) {
        None => Some(Map::new()),
        Some(value) => value.as_object().cloned(),
    };
    let overrides = map("skillOverrides")?
        .into_iter()
        .map(|(name, value)| {
            let value = match value.as_str()? {
                "off" => (false, false),
                "user-invocable-only" => (true, true),
                "on" | "name-only" => (true, false),
                _ => return None,
            };
            Some((name, value))
        })
        .collect::<Option<_>>()?;
    Some((overrides, map("enabledPlugins")?))
}

/// The settings files of a folder; each overrules the ones before it.
fn settings_files(folder: &Path, cwd: Option<&Path>, env: &Env) -> Vec<PathBuf> {
    let mut paths = vec![folder.join("settings.json")];
    paths.extend(cwd.map(|cwd| cwd.join(".claude/settings.json")));
    paths.extend(cwd.map(|cwd| cwd.join(".claude/settings.local.json")));
    if let Some(root) = cwd.and_then(repository).filter(|root| Some(*root) != cwd) {
        paths.push(root.join(".claude/settings.local.json"));
    }
    paths.extend(managed_settings(env));
    paths
}

fn rules(folder: &Path, cwd: Option<&Path>, env: &Env) -> Rules {
    let shared = cwd.map(|cwd| cwd.join(".claude/settings.json"));
    let managed = managed_settings(env);
    let mut rules = Rules::default();
    for path in settings_files(folder, cwd, env) {
        let Some(settings) = read_settings(&path) else {
            continue;
        };
        let Some((overrides, plugins)) = skill_settings(&settings) else {
            tracing::debug!(path = %path.display(), "ignored the skill settings of a file");
            continue;
        };
        rules.overrides.extend(overrides);
        for (key, enabled) in plugins {
            let Some(enabled) = enabled.as_bool() else {
                // Other forms replace what an earlier file said without turning the plugin on.
                rules.plugins.remove(&key);
                continue;
            };
            if managed.contains(&path)
                && let Some((name, _)) = key.split_once('@')
            {
                rules.managed_plugins.insert(plugin_key(name));
            }
            rules.plugins.insert(key, enabled);
        }
        // Claude Code ignores this switch in settings that a project shares.
        if Some(&path) != shared.as_ref() {
            let off = |name: &str| settings.get(name) == Some(&Value::Bool(false));
            rules.hides_synced_plugins |= off("syncClaudeAiPlugins");
            rules.hides_synced_skills |= off("syncClaudeAiSkills");
        }
    }
    rules
}

/// `--add-dir` takes every word up to the next flag.
pub(crate) fn added_folders(arguments: &[String]) -> Vec<String> {
    let mut folders = Vec::new();
    let mut collecting = false;
    for word in arguments.iter().take_while(|word| *word != "--") {
        if word == "--add-dir" {
            collecting = true;
        } else if let Some(folder) = word.strip_prefix("--add-dir=") {
            folders.push(folder.to_owned());
            collecting = false;
        } else if word.starts_with('-') {
            collecting = false;
        } else if collecting {
            folders.push(word.clone());
        }
    }
    folders
}

fn strings(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::String(one) => Some(vec![one.clone()]),
        Value::Array(many) => many
            .iter()
            .map(|one| one.as_str().map(str::to_owned))
            .collect(),
        _ => None,
    }
}

#[derive(Default)]
struct Manifest {
    name: Option<String>,
    skills: Option<Vec<String>>,
    off_by_default: bool,
}

fn manifest(plugin: &Path) -> Option<Manifest> {
    let read = json(&plugin.join(".claude-plugin/plugin.json"))?;
    let name = match read.as_object()?.get("name") {
        None => None,
        Some(name) => Some(name.as_str().filter(|name| !name.is_empty())?.to_owned()),
    };
    let skills = match read.get("skills") {
        None => None,
        Some(skills) => Some(strings(skills)?),
    };
    let off_by_default = read.get("defaultEnabled") == Some(&Value::Bool(false));
    Some(Manifest {
        name,
        skills,
        off_by_default,
    })
}

/// The declared folders that lie inside the plugin, also behind links.
fn contained(plugin: &Path, declared: &[String]) -> Vec<PathBuf> {
    let Ok(real) = plugin.canonicalize() else {
        return Vec::new();
    };
    let plugin = tidy(plugin);
    declared
        .iter()
        .map(|folder| resolve(&plugin, folder))
        .filter(|folder| {
            folder.starts_with(&plugin)
                && folder
                    .canonicalize()
                    .is_ok_and(|folder| folder.starts_with(&real))
        })
        .collect()
}

fn plugin_roots(
    plugin: &Path,
    scope: &'static str,
    prefix: &str,
    manifest: Option<&Manifest>,
    listed: Option<&[String]>,
) -> Vec<Root> {
    let usual = plugin.join("skills");
    // A marketplace's own list replaces the plugin's; the plugin's folder itself means skills/.
    let listed = contained(plugin, listed.unwrap_or_default());
    if !listed.is_empty() {
        return listed
            .into_iter()
            .map(|folder| {
                if folder == tidy(plugin) {
                    usual.clone()
                } else {
                    folder
                }
            })
            .map(|folder| Root::plugin(folder, scope, prefix))
            .collect();
    }
    let declared = manifest.and_then(|manifest| manifest.skills.as_deref());
    let mut roots = Vec::new();
    if usual.exists() {
        roots.push(usual);
    } else if declared.is_none() && plugin.join("SKILL.md").exists() {
        roots.push(plugin.to_owned());
    }
    roots.extend(contained(plugin, declared.unwrap_or_default()));
    roots
        .into_iter()
        .map(|folder| Root::plugin(folder, scope, prefix))
        .collect()
}

/// Names of folders, and of links that may lead to one.
fn folders(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| !kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort_unstable();
    names
}

/// The plugin in a folder, or the plugins directly inside it.
fn inline_plugins(directory: PathBuf) -> Vec<PathBuf> {
    if [".claude-plugin/plugin.json", "skills", "SKILL.md"]
        .iter()
        .any(|part| directory.join(part).exists())
    {
        return vec![directory];
    }
    folders(&directory)
        .into_iter()
        .map(|name| directory.join(name))
        .filter(|plugin| plugin.join(".claude-plugin/plugin.json").exists())
        .collect()
}

/// Plugins of `--plugin-dir` and then of `CLAUDE_CODE_PLUGIN_DIRS`, with their names.
fn inline_roots(
    from_arguments: &[String],
    from_environment: &str,
    cwd: Option<&Path>,
    rules: &Rules,
    home: &Path,
) -> (Vec<Root>, HashSet<String>) {
    let (mut roots, mut names, mut seen) = (Vec::new(), HashSet::new(), HashSet::new());
    let given = from_arguments
        .iter()
        .filter_map(|folder| in_folder(cwd, folder));
    let set = from_environment
        .split(if cfg!(windows) { ';' } else { ':' })
        .map(|folder| env::expand_home(folder.trim(), home))
        .filter(|folder| folder.is_absolute())
        .map(|folder| tidy(&folder));
    for plugin in given.chain(set).flat_map(inline_plugins) {
        if !seen.insert(plugin.clone()) {
            continue;
        }
        let manifest = manifest(&plugin);
        let name = manifest.as_ref().and_then(|manifest| manifest.name.clone());
        let Some(name) = name.or_else(|| folder_name(&plugin)) else {
            continue;
        };
        let on = rules.plugins.get(&format!("{name}@inline")).copied();
        let on = on.unwrap_or(
            !manifest
                .as_ref()
                .is_some_and(|manifest| manifest.off_by_default),
        );
        // An organization's setting decides about the name, whichever it is.
        if !on || rules.managed_plugins.contains(&plugin_key(&name)) {
            continue;
        }
        names.insert(plugin_key(&name));
        roots.extend(plugin_roots(
            &plugin,
            "user",
            &name,
            manifest.as_ref(),
            None,
        ));
    }
    (roots, names)
}

fn folder_name(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_string_lossy().into_owned())
}

/// A folder of the launch arguments; a relative one needs the folder of the chat.
fn in_folder(cwd: Option<&Path>, folder: &str) -> Option<PathBuf> {
    if folder.is_empty() {
        return None;
    }
    match cwd {
        Some(cwd) => Some(resolve(cwd, folder)),
        None => Path::new(folder)
            .is_absolute()
            .then(|| tidy(Path::new(folder))),
    }
}

/// What a marketplace says about one of its plugins.
#[derive(Clone, Default)]
struct Listed {
    source: Option<String>,
    skills: Option<Vec<String>>,
}

struct Marketplace {
    /// Set for a marketplace that is a folder of this computer.
    folder: Option<PathBuf>,
    plugins: HashMap<String, Listed>,
}

fn marketplace(known: &Value) -> Marketplace {
    let empty = Marketplace {
        folder: None,
        plugins: HashMap::new(),
    };
    let Some(place) = known["installLocation"]
        .as_str()
        .filter(|place| !place.is_empty())
    else {
        return empty;
    };
    let source = known.get("source");
    if source.is_some_and(|source| !source["source"].is_string()) {
        return empty;
    }
    let folder = source.is_some_and(|source| source["source"] == "directory");
    let mut plugins = HashMap::new();
    let listed = json(&Path::new(place).join(".claude-plugin/marketplace.json"));
    for entry in listed
        .as_ref()
        .and_then(|l| l["plugins"].as_array())
        .into_iter()
        .flatten()
    {
        let (Some(name), Some(source)) = (entry["name"].as_str(), entry.get("source")) else {
            continue;
        };
        let skills = match entry.get("skills").map(strings) {
            Some(None) => continue,
            Some(skills) => skills,
            None => None,
        };
        let listed = Listed {
            source: source.as_str().map(str::to_owned),
            skills,
        };
        plugins.entry(name.to_owned()).or_insert(listed);
    }
    Marketplace {
        folder: folder.then(|| PathBuf::from(place)),
        plugins,
    }
}

struct Install {
    scope: String,
    path: PathBuf,
    project: Option<PathBuf>,
}

fn install(record: &Value, base: &Path) -> Option<Install> {
    let scope = record["scope"].as_str()?;
    if !matches!(scope, "user" | "project" | "local" | "managed") {
        return None;
    }
    let path = |name: &str| record[name].as_str().filter(|path| !path.is_empty());
    let project = match record.get("projectPath") {
        None => None,
        Some(_) => Some(resolve(base, path("projectPath")?)),
    };
    Some(Install {
        scope: scope.to_owned(),
        path: resolve(base, path("installPath")?),
        project,
    })
}

fn installed_roots(
    plugins: &Path,
    cwd: Option<&Path>,
    rules: &Rules,
    claimed: &mut HashSet<String>,
) -> Vec<Root> {
    let Some(installed) = json(&plugins.join("installed_plugins.json")) else {
        return Vec::new();
    };
    let Some(installed) = installed["plugins"].as_object() else {
        return Vec::new();
    };
    if !installed.values().all(Value::is_array) {
        return Vec::new();
    }
    let base = cwd.unwrap_or(Path::new("."));
    let inline = claimed.clone();
    let known = json(&plugins.join("known_marketplaces.json")).unwrap_or_default();
    // Claude Code sees the real folder; the records keep the path as it was written.
    let workspace = cwd.map(|cwd| dunce(cwd).unwrap_or_else(|| tidy(cwd)));
    let repository = workspace.as_deref().and_then(plugin_repository);
    let mut repositories: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let mut marketplaces: HashMap<String, Marketplace> = HashMap::new();
    let mut roots = Vec::new();
    let mut keys: Vec<_> = installed.iter().collect();
    keys.sort_unstable_by_key(|(key, _)| *key);
    for (key, records) in keys {
        if rules.plugins.get(key) != Some(&true) {
            continue;
        }
        let mut installs = records
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|record| install(record, base))
            .filter(|install| {
                if matches!(install.scope.as_str(), "user" | "managed") {
                    return true;
                }
                let (Some(project), Some(workspace)) = (&install.project, &workspace) else {
                    return false;
                };
                project == workspace
                    || repository.is_some()
                        && *repositories
                            .entry(project.clone())
                            .or_insert_with(|| plugin_repository(project))
                            == repository
            })
            .collect::<Vec<_>>();
        let present = installs.iter().position(|install| install.path.exists());
        if installs.is_empty() {
            continue;
        }
        let install = installs.swap_remove(present.unwrap_or(0));
        let scope = if matches!(install.scope.as_str(), "user" | "managed") {
            "user"
        } else {
            "project"
        };
        let (mut listed, mut live) = (Listed::default(), None);
        if let Some((name, place)) = key.rsplit_once('@').filter(|(name, _)| !name.is_empty()) {
            let place = marketplaces
                .entry(place.to_owned())
                .or_insert_with(|| marketplace(&known[place]));
            listed = place.plugins.get(name).cloned().unwrap_or_default();
            // A marketplace that is a folder is read from there, not from the copy.
            live =
                place
                    .folder
                    .as_ref()
                    .zip(listed.source.as_ref())
                    .and_then(|(folder, source)| {
                        let live = resolve(folder, source);
                        (live.starts_with(tidy(folder)) && live.exists()).then_some(live)
                    });
        }
        // Its list of skills counts only for a plugin at the root of the marketplace.
        let at_root = listed.source.as_ref().is_some_and(|source| {
            source
                .split(['/', '\\'])
                .all(|part| matches!(part, "" | "."))
        });
        let path = live.unwrap_or(install.path);
        let manifest = manifest(&path);
        let name = manifest.as_ref().and_then(|manifest| manifest.name.clone());
        let name = name.unwrap_or_else(|| key.split('@').next().unwrap_or_default().to_owned());
        if name.is_empty() || inline.contains(&plugin_key(&name)) {
            continue;
        }
        if present.is_some() {
            claimed.insert(plugin_key(&name));
        }
        let skills = listed.skills.as_deref().filter(|_| at_root);
        roots.extend(plugin_roots(&path, scope, &name, manifest.as_ref(), skills));
    }
    roots
}

fn dunce(path: &Path) -> Option<PathBuf> {
    vanish_settings::files::dunce_canonicalize(path).ok()
}

/// The folder a claude.ai account is synced to, `<organization>_<account>`. Claude Code notes which
/// account is signed in next to its sign-in, where Vanish does not look: with several synced
/// accounts in one folder their skills are left out.
fn synced_account(synced: &Path, env: &Env) -> Option<String> {
    let id = |name: &str| {
        env::get(env, name)
            .filter(|id| ACCOUNT.is_match(id))
            .map(str::to_lowercase)
    };
    let named = id("CLAUDE_CODE_ORGANIZATION_UUID").map(|organization| {
        let account = id("CLAUDE_CODE_ACCOUNT_UUID").unwrap_or_else(|| "unbound".to_owned());
        format!("{organization}_{account}")
    });
    let mut markers = std::fs::read_dir(synced)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| name.strip_prefix(".bucket-").map(str::to_owned));
    match named {
        Some(named) => markers.find(|marker| *marker == named),
        None => markers.next().filter(|_| markers.next().is_none()),
    }
}

fn synced_roots(
    folder: &Path,
    env: &Env,
    rules: &Rules,
    claimed: &mut HashSet<String>,
) -> Vec<Root> {
    let synced = folder.join("plugins/synced");
    let Some(account) = synced_account(&synced, env) else {
        return Vec::new();
    };
    let account = synced.join(account);
    let list = json(&account.join("manifest.json")).unwrap_or_default();
    let mut roots = Vec::new();
    for row in list["plugins"].as_array().into_iter().flatten() {
        let (Some(name), true) = (row["name"].as_str(), row["pluginId"].is_string()) else {
            continue;
        };
        let generation = match row.get("generation") {
            None => None,
            Some(generation) if generation.is_number() => generation.as_u64().filter(|g| *g >= 2),
            Some(_) => continue,
        };
        let name = NOT_FOLDER.replace_all(name, "_");
        let name = name.trim_end_matches(['.', ' ']);
        if name.is_empty() || name.starts_with('.') {
            continue;
        }
        let plugin = account.join(match generation {
            Some(generation) => format!("{name}~g{generation}"),
            None => name.to_owned(),
        });
        let manifest = manifest(&plugin);
        let name = manifest
            .as_ref()
            .and_then(|m| m.name.clone())
            .unwrap_or_else(|| name.to_owned());
        let off = rules.plugins.iter().any(|(key, on)| {
            !on && key
                .strip_suffix("@synced")
                .is_some_and(|key| plugin_key(key) == plugin_key(&name))
        });
        // The first plugin of a name has it.
        if off || !claimed.insert(plugin_key(&name)) {
            continue;
        }
        roots.extend(plugin_roots(
            &plugin,
            "user",
            &name,
            manifest.as_ref(),
            None,
        ));
    }
    roots
}

fn head(contents: &str) -> Result<Option<Fields>, ()> {
    let Some(head) = HEAD.captures(contents) else {
        return Ok(None);
    };
    let head = &head[1];
    let read = |head: &str| frontmatter::fields(head, true);
    let fields = read(head).or_else(|()| {
        let quoted = frontmatter::quote_colons(head);
        read(&quoted).or_else(|()| read(&frontmatter::quote_special(&quoted)))
    })?;
    // A head without fields says nothing Claude Code can use.
    fields.map(Some).ok_or(())
}

fn skill(root: &Root, single: bool, entry: &str, rules: &Rules) -> Option<ServerProviderSkill> {
    let path = if single {
        root.directory.join("SKILL.md")
    } else {
        root.directory.join(entry).join("SKILL.md")
    };
    let fields = head(&text(&path)?).ok()?;
    let field = |name: &str| fields.as_ref().and_then(|fields| fields.get(name));
    let written = |name: &str| {
        let text = field(name)?.text()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let folder = entry.trim();
    if folder.is_empty() {
        return None;
    }
    let mut name = folder.to_owned();
    let mut rule = None;
    if let Some(prefix) = &root.prefix {
        // Skills in folders are called like the folder; only a plugin that is one skill names it.
        let named = written("name").filter(|_| single).map(|name| {
            name.strip_prefix(&format!("{prefix}:"))
                .map_or(name.clone(), str::to_owned)
        });
        let bare = named
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| entry.to_owned());
        let bare = if root.synced {
            entry.into()
        } else {
            NOT_NAME.replace_all(&bare, "-")
        };
        name = format!("{prefix}:{bare}");
        // Only names the composer can call are offered.
        if !MENTION.is_match(&name) || !name.contains(|c: char| c.is_ascii_alphabetic()) {
            return None;
        }
        if root.synced {
            rule = rules
                .overrides
                .get(&name)
                .or_else(|| rules.overrides.get(folder));
        }
    } else {
        // Claude Code keeps this name for synced skills.
        let reserved = |name: &str| {
            name.to_lowercase()
                .strip_prefix(SYNCED)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
        };
        if reserved(folder) || written("name").is_some_and(|name| reserved(&name)) {
            return None;
        }
        rule = rules.overrides.get(folder);
    }
    let (enabled, only_user) = rule.copied().unwrap_or((true, false));
    let truth = |name: &str| field(name).and_then(frontmatter::Field::truth);
    Some(ServerProviderSkill {
        name,
        description: written("description"),
        path: path.to_string_lossy().into_owned(),
        scope: Some(root.scope.to_owned()),
        enabled,
        display_name: None,
        short_description: None,
        user_invocation_only: (only_user || truth("disable-model-invocation") == Some(true))
            .then_some(true),
        user_invocable: (truth("user-invocable") == Some(false)).then_some(false),
    })
}

/// Which releases Claude Code's own updater follows, by the name npm has for them.
pub(crate) fn release_channel(env: &Env) -> &'static str {
    let sources = Sources {
        folder: None,
        launch_args: String::new(),
        env: env.clone(),
    };
    let (own, managed) = sources.settings();
    let channel = |settings: &Settings| match settings.get("autoUpdatesChannel")?.as_str()? {
        "stable" => Some("stable"),
        "latest" => Some("latest"),
        _ => None,
    };
    let chosen = own.iter().chain(&managed).filter_map(channel).next_back();
    chosen.unwrap_or("latest")
}

impl Sources {
    fn home(&self) -> PathBuf {
        env::home(&self.env)
    }

    /// The folder with Claude Code's settings, as the program sees it.
    fn config(&self, cwd: Option<&Path>) -> PathBuf {
        if let Some(folder) = &self.folder {
            return tidy(folder);
        }
        match env::get(&self.env, "CLAUDE_CONFIG_DIR")
            .map(str::trim)
            .filter(|dir| !dir.is_empty())
        {
            Some(dir) => resolve(cwd.unwrap_or(Path::new("")), dir),
            None => self.home().join(".claude"),
        }
    }

    /// Claude Code's settings that hold on the whole machine: the user's own, and those of an
    /// organization, by which the user's are overruled.
    pub(crate) fn settings(&self) -> (Option<Settings>, Vec<Settings>) {
        let folder = self.config(None);
        // What an organization's account sends, as Claude Code last stored it.
        let sent = read_settings(&folder.join("remote-settings.json"));
        let managed = managed_settings(&self.env)
            .into_iter()
            .filter_map(|path| read_settings(&path));
        (
            read_settings(&folder.join("settings.json")),
            managed.chain(sent).collect(),
        )
    }

    /// What Claude Code takes for a setting in a folder.
    pub(crate) fn setting(&self, cwd: Option<&Path>, name: &str) -> Option<Value> {
        settings_files(&self.config(cwd), cwd, &self.env)
            .into_iter()
            .filter_map(|path| read_settings(&path)?.get(name).cloned())
            .next_back()
    }

    /// The plugin folders set in the user's or an organization's settings.
    fn plugin_folders(&self, folder: &Path) -> Option<String> {
        std::iter::once(folder.join("settings.json"))
            .chain(managed_settings(&self.env))
            .filter_map(|path| read_settings(&path))
            .filter_map(|settings| {
                Some(
                    variable(&settings, "CLAUDE_CODE_PLUGIN_DIRS")?
                        .as_str()?
                        .to_owned(),
                )
            })
            .next_back()
    }

    /// The skills for a folder, by name. The first of a name wins. Reads the disk.
    pub(crate) fn skills(&self, cwd: Option<&Path>) -> Vec<ServerProviderSkill> {
        let env = &self.env;
        let folder = self.config(cwd);
        let rules = rules(&folder, cwd, env);
        let arguments = vanish_codex::tokenize(&self.launch_args);

        let mut roots = Vec::new();
        if let Some(managed) = managed_folder(env) {
            roots.push(Root::plain(managed.join(".claude/skills"), "user"));
        }
        roots.push(Root::plain(folder.join("skills"), "user"));
        roots.extend(cwd.map(|cwd| Root::plain(cwd.join(".claude/skills"), "project")));
        for added in added_folders(&arguments)
            .iter()
            .filter_map(|added| in_folder(cwd, added))
        {
            roots.push(Root::plain(added.join(".claude/skills"), "project"));
        }
        let synced = folder.join("skills/synced");
        if !rules.hides_synced_skills
            && let Some(account) = synced_account(&synced, env)
        {
            roots.push(Root {
                synced: true,
                ..Root::plugin(synced.join(account), "user", SYNCED)
            });
        }
        let from_env = self.plugin_folders(&folder);
        let from_env = from_env
            .as_deref()
            .or_else(|| env::get(env, "CLAUDE_CODE_PLUGIN_DIRS"));
        let (inline, mut claimed) = inline_roots(
            &launch::values(&arguments, "plugin-dir"),
            from_env.unwrap_or_default(),
            cwd,
            &rules,
            &self.home(),
        );
        roots.extend(inline);
        let plugins =
            match env::get(env, "CLAUDE_CODE_PLUGIN_CACHE_DIR").filter(|dir| !dir.is_empty()) {
                Some(dir) => resolve(
                    cwd.unwrap_or(Path::new("")),
                    env::expand_home(dir, &self.home()),
                ),
                None => folder.join("plugins"),
            };
        roots.extend(installed_roots(&plugins, cwd, &rules, &mut claimed));
        if !rules.hides_synced_plugins {
            roots.extend(synced_roots(&folder, env, &rules, &mut claimed));
        }

        let mut skills: Vec<ServerProviderSkill> = Vec::new();
        let mut names = HashSet::new();
        for root in &roots {
            let single = root.prefix.is_some() && root.directory.join("SKILL.md").exists();
            let entries = if single {
                folder_name(&root.directory).into_iter().collect()
            } else {
                folders(&root.directory)
            };
            for skill in entries
                .iter()
                .filter_map(|entry| skill(root, single, entry, &rules))
            {
                if names.insert(skill.name.clone()) {
                    skills.push(skill);
                }
            }
        }
        skills.sort_by(|left, right| version::alphabetical(&left.name, &right.name));
        skills
    }
}
