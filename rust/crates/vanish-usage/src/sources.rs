//! Which accounts may be read, and where each keeps its history.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;
use vanish_codex::HomeLayout;
use vanish_contracts::{
    ClaudeSettings, CodexSettings, ProviderInstanceConfig, ProviderUsageAccess, ServerSettings,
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
        let value = if name == "CODEX_HOME" || name == "CLAUDE_CONFIG_DIR" {
            expand_home(&variable.value, home)
                .to_string_lossy()
                .into_owned()
        } else {
            variable.value.clone()
        };
        env.insert(name, value);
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
                let from_env =
                    variable(&env, "CODEX_HOME").filter(|_| config.home_path.trim().is_empty());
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
