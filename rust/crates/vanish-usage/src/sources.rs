//! Which accounts may be read, and where each keeps its history.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;
use vanish_codex::HomeLayout;
use vanish_contracts::{
    ClaudeSettings, CodexSettings, CodexSettingsSetupMode, EnvironmentValue,
    ProviderInstanceConfig, ProviderUsageAccess, ServerSettings,
};

use crate::reader::Format;

pub(crate) const CLAUDE: &str = "claudeAgent";
pub(crate) const CODEX: &str = "codex";
pub(crate) const ANTIGRAVITY: &str = "antigravity";

/// One configured account, or the driver's default when it is not configured.
pub(crate) struct Instance<'a> {
    pub id: &'a str,
    pub config: Option<&'a ProviderInstanceConfig>,
}

fn config_flag(config: Option<&ProviderInstanceConfig>) -> Option<bool> {
    config?.config.as_ref()?.get("enabled")?.as_bool()
}

fn enabled(driver: &str, config: Option<&ProviderInstanceConfig>) -> bool {
    let set = config.and_then(|config| config.enabled);
    let flag = config_flag(config);
    if set == Some(false) || flag == Some(false) {
        return false;
    }
    set.or(flag).unwrap_or(driver != ANTIGRAVITY)
}

/// Enabled instances of `driver` with this answer to "may usage read it": only those the
/// user allowed are ever read; `None` lists those nobody has answered for.
pub(crate) fn instances<'a>(
    settings: &'a ServerSettings,
    driver: &'static str,
    access: Option<ProviderUsageAccess>,
) -> Vec<Instance<'a>> {
    let mut all: Vec<Instance<'a>> = settings
        .provider_instances
        .iter()
        .filter(|(_, config)| config.driver.as_str() == driver)
        .map(|(id, config)| Instance {
            id: id.as_str(),
            config: Some(config),
        })
        .collect();
    if !settings
        .provider_instances
        .keys()
        .any(|id| id.as_str() == driver)
    {
        all.push(Instance {
            id: driver,
            config: None,
        });
    }
    all.retain(|instance| {
        enabled(driver, instance.config)
            && instance.config.and_then(|config| config.usage_access) == access
    });
    all
}

/// The variables an instance runs with.
pub(crate) fn environment(
    instance: &Instance<'_>,
    host: &BTreeMap<String, String>,
    home: &Path,
) -> BTreeMap<String, String> {
    let mut env = host.clone();
    let variables = instance
        .config
        .and_then(|config| config.environment.as_ref());
    for variable in variables.into_iter().flatten() {
        // Windows reads names without regard to case.
        let name = if cfg!(windows) {
            let name = variable.name.to_uppercase();
            env.retain(|inherited, _| inherited.to_uppercase() != name);
            name
        } else {
            variable.name.clone()
        };
        match &variable.value {
            EnvironmentValue::Text(value) => {
                let value = if name == "CODEX_HOME" || name == "CLAUDE_CONFIG_DIR" {
                    expand_home(value, home).to_string_lossy().into_owned()
                } else {
                    value.clone()
                };
                env.insert(name, value);
            }
            // Without the value, an inherited variable must not stand in for it.
            EnvironmentValue::Secret(_) => {
                env.remove(&name);
            }
        }
    }
    env
}

/// A trimmed, non-empty variable.
pub(crate) fn variable<'a>(env: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    let value = env.get(name).or_else(|| {
        cfg!(windows)
            .then(|| env.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)))
            .flatten()
            .map(|(_, value)| value)
    })?;
    Some(value.trim()).filter(|value| !value.is_empty())
}

pub(crate) fn expand_home(value: &str, home: &Path) -> PathBuf {
    match value.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => PathBuf::from(value),
    }
}

/// Absolute, without `.` and `..`.
pub(crate) fn absolute(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The name of an account's own folder: ids that differ only in case stay apart on file
/// systems that ignore it.
pub(crate) fn folder_name(instance_id: &str) -> String {
    instance_id
        .bytes()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A transcript folder of one account.
pub(crate) struct Directory {
    pub format: Format,
    /// Names the source.
    pub dir: PathBuf,
    /// Everything read under that name; the first one holds the active transcripts.
    pub roots: Vec<PathBuf>,
}

pub(crate) struct Places<'a> {
    pub env: &'a BTreeMap<String, String>,
    pub home: &'a Path,
    pub state_dir: &'a Path,
}

fn settings_of<T: serde::de::DeserializeOwned>(instance: &Instance<'_>) -> Option<T> {
    let value = instance
        .config
        .and_then(|config| config.config.clone())
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    serde_json::from_value(value).ok()
}

impl Places<'_> {
    pub fn directory(&self, driver: &str, instance: &Instance<'_>) -> Option<Directory> {
        let env = environment(instance, self.env, self.home);
        match driver {
            CLAUDE => {
                let config: ClaudeSettings = settings_of(instance)?;
                let configured = config.home_path.trim();
                let home = if configured.is_empty() {
                    variable(&env, "CLAUDE_CONFIG_DIR")
                        .map_or_else(|| self.home.join(".claude"), PathBuf::from)
                } else {
                    expand_home(configured, self.home)
                };
                let dir = absolute(&home.join("projects"));
                Some(Directory {
                    format: Format::Claude,
                    roots: vec![dir.clone()],
                    dir,
                })
            }
            CODEX => {
                let config: CodexSettings = settings_of(instance)?;
                let from_env = variable(&env, "CODEX_HOME").filter(|_| {
                    config.setup_mode != Some(CodexSettingsSetupMode::Managed)
                        && config.home_path.trim().is_empty()
                });
                let layout = HomeLayout::new(
                    from_env.unwrap_or(&config.home_path),
                    &config.shadow_home_path,
                    self.home,
                );
                let dir = absolute(&layout.shared_home.join("sessions"));
                Some(Directory {
                    format: Format::Codex,
                    roots: vec![
                        dir.clone(),
                        absolute(&layout.shared_home.join("archived_sessions")),
                        crate::sample::directory(self.state_dir, instance.id),
                    ],
                    dir,
                })
            }
            _ => None,
        }
    }
}

/// Names one Windows folder alike from the Windows server and from a WSL server reading it
/// through drvfs, when the desktop app gave both the same `scope`.
pub(crate) fn physical_source_id(dir: &Path, scope: &str) -> Option<String> {
    #[cfg(windows)]
    let windows_path = {
        let real = dunce::canonicalize(dir)
            .ok()?
            .to_string_lossy()
            .into_owned();
        normalize_windows(&real)
    };
    #[cfg(not(windows))]
    let windows_path = {
        let info = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
        let dir = dir.to_str()?;
        let (mount_point, windows_root) = windows_mount(&info, dir)?;
        let mut names = vec![windows_root];
        let mut current = PathBuf::from(&mount_point);
        for part in dir
            .get(mount_point.len()..)?
            .split('/')
            .filter(|p| !p.is_empty())
        {
            let name = on_disk_name(&current, part)?;
            current.push(&name);
            names.push(name);
        }
        names.join("\\")
    };
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{scope}\0{windows_path}").as_bytes());
    Some(
        digest
            .iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}

fn normalize_windows(path: &str) -> String {
    let mut path = path.strip_suffix('\\').unwrap_or(path).to_owned();
    if path.as_bytes().get(1) == Some(&b':')
        && let Some(drive) = path.get_mut(..1)
    {
        drive.make_ascii_uppercase();
    }
    path
}

/// drvfs keeps the casing a path was typed with; Windows reports the names on disk.
#[cfg(not(windows))]
fn on_disk_name(folder: &Path, part: &str) -> Option<String> {
    let names: Vec<String> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    if names.iter().any(|name| name == part) {
        return Some(part.to_owned());
    }
    let folded = part.to_uppercase();
    let mut matches = names
        .into_iter()
        .filter(|name| name.to_uppercase() == folded);
    matches.next().filter(|_| matches.next().is_none())
}

/// The mount point and Windows folder behind the deepest drvfs mount holding `dir`.
#[cfg(any(not(windows), test))]
fn windows_mount(mount_info: &str, dir: &str) -> Option<(String, String)> {
    let unescape = |field: &str| {
        let mut out = String::new();
        let mut rest = field;
        while let Some(at) = rest.find('\\') {
            out.push_str(&rest[..at]);
            let code = rest.get(at + 1..at + 4);
            match code.and_then(|code| u8::from_str_radix(code, 8).ok()) {
                Some(byte) => {
                    out.push(char::from(byte));
                    rest = &rest[at + 4..];
                }
                None => {
                    out.push('\\');
                    rest = &rest[at + 1..];
                }
            }
        }
        out.push_str(rest);
        out
    };
    let is_root = |source: &str| {
        let body = source.strip_suffix('\\').unwrap_or(source);
        let drive = body.len() == 2 && body.ends_with(':');
        let share = body
            .strip_prefix("\\\\")
            .is_some_and(|share| share.split('\\').filter(|p| !p.is_empty()).count() == 2);
        drive || share
    };
    let mut deepest: Option<(String, Option<String>)> = None;
    for line in mount_info.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let Some(separator) = (6..fields.len()).find(|&i| fields[i] == "-") else {
            continue;
        };
        let mount_point = unescape(fields[4]);
        let contains = mount_point == "/"
            || dir == mount_point
            || dir.starts_with(&format!("{}/", mount_point.trim_end_matches('/')));
        if !contains
            || deepest
                .as_ref()
                .is_some_and(|d| d.0.len() > mount_point.len())
        {
            continue;
        }
        // WSL2 mounts drives over 9p with `aname=drvfs;path=C:\`; WSL1 as `drvfs`.
        let options: Vec<&str> = fields
            .get(separator + 3)
            .map_or_else(Vec::new, |o| o.split([',', ';']).collect());
        let source = if options.contains(&"aname=drvfs") {
            options
                .iter()
                .find_map(|option| option.strip_prefix("path="))
                .map(str::to_owned)
        } else if fields.get(separator + 1) == Some(&"drvfs") {
            fields.get(separator + 2).map(|source| unescape(source))
        } else {
            None
        };
        let windows_root = source.filter(|source| is_root(source)).map(|source| {
            let mut path = normalize_windows(&source);
            for part in unescape(fields[3]).split('/').filter(|p| !p.is_empty()) {
                path.push('\\');
                path.push_str(part);
            }
            path
        });
        deepest = Some((mount_point, windows_root));
    }
    let (mount_point, windows_root) = deepest?;
    Some((mount_point, windows_root?))
}

#[cfg(test)]
mod tests {
    use super::windows_mount;

    #[test]
    fn finds_the_windows_folder_behind_a_drvfs_mount() {
        let info = "24 1 8:32 / / rw,relatime shared:1 - ext4 /dev/sdc rw,discard\n\
81 24 0:61 / /mnt/drive\\040c rw,noatime shared:2 - 9p C:\\134 rw,dirsync,aname=drvfs;path=C:\\;uid=1000;symlinkroot=/mnt/,mmap";
        let found = windows_mount(info, "/mnt/drive c/users/user/.claude");
        assert_eq!(
            found,
            Some(("/mnt/drive c".to_owned(), "C:".to_owned())),
            "{found:?}"
        );
        assert_eq!(windows_mount(info, "/home/user/.claude"), None);
    }
}
