//! The scripts of a project: what its settings say, and the change that saves one.
//!
//! A project has the scripts set for it, else those of every project. A script's id also names its
//! keyboard shortcut, so an id is used once per server.

use serde_json::{Value, json};
use vanish_contracts::{
    ClientServerSettingsPatch, ProjectScript, ProjectScriptIcon, ServerConfig,
    VanishProjectFileScript,
};

use crate::{ProjectShell, Projects};

/// The longest id a shortcut can name.
const LONGEST_ID: usize = 24;

/// What the editor of a script knows. The rest of an existing script stays as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// None makes a new one.
    pub id: Option<String>,
    pub name: String,
    pub command: String,
    pub icon: ProjectScriptIcon,
    pub on_worktree: bool,
    /// The agent waits until the script for a new worktree has ended.
    pub wait: bool,
    pub on_settle: bool,
    pub stop_on_settle: bool,
    /// The page the script serves, and whether it opens with it.
    pub preview: Option<String>,
    pub open_preview: bool,
}

/// The scripts a project has, in order.
#[must_use]
pub fn scripts<'a>(config: &'a ServerConfig, project: &'a ProjectShell) -> &'a [ProjectScript] {
    if let Some(own) = own(config, project) {
        return own;
    }
    let settings = &config.settings;
    if settings.project_settings_folded {
        return &settings.default_project_scripts;
    }
    // Servers from before the settings of a project were one record.
    match settings.project_script_overrides.get(&project.id) {
        Some(Some(own)) => own,
        None if !project.scripts.is_empty() => &project.scripts,
        _ => &settings.default_project_scripts,
    }
}

/// The list of a project that does not use the one of every project.
#[must_use]
pub fn own<'a>(config: &'a ServerConfig, project: &ProjectShell) -> Option<&'a [ProjectScript]> {
    config
        .settings
        .project_settings_overrides
        .get(&project.id)
        .and_then(|own| own.default_project_scripts.as_deref())
}

/// The scripts of a project, or without one those of every project.
#[must_use]
pub fn list<'a>(
    config: &'a ServerConfig,
    project: Option<&'a ProjectShell>,
) -> &'a [ProjectScript] {
    project.map_or(&config.settings.default_project_scripts, |project| {
        scripts(config, project)
    })
}

/// The one a single press runs.
#[must_use]
pub fn primary(scripts: &[ProjectScript]) -> Option<&ProjectScript> {
    let settles = |script: &ProjectScript| script.run_on_settle == Some(true);
    scripts
        .iter()
        .find(|script| !script.run_on_worktree_create && !settles(script))
        .or_else(|| scripts.iter().find(|script| !settles(script)))
}

/// The scripts the project's file declares and the list does not have.
#[must_use]
pub fn declared<'a>(
    file: &'a [VanishProjectFileScript],
    list: &[ProjectScript],
) -> Vec<&'a VanishProjectFileScript> {
    file.iter()
        .filter(|declared| {
            !list.iter().any(|script| {
                script.command == declared.command
                    || script.name.to_lowercase() == declared.name.to_lowercase()
            })
        })
        .collect()
}

/// The change that saves a script, and the script's id.
///
/// # Errors
/// For a script that is not there any more.
pub fn save(
    config: &ServerConfig,
    projects: &Projects,
    project: Option<&ProjectShell>,
    edit: &Edit,
) -> Result<(ClientServerSettingsPatch, String), String> {
    let mut scripts = list(config, project).to_vec();
    // One script at most runs for a new worktree, and one when a thread is settled.
    for other in &mut scripts {
        if edit.on_worktree {
            other.run_on_worktree_create = false;
        }
        if edit.on_settle && other.run_on_settle == Some(true) {
            other.run_on_settle = Some(false);
        }
    }
    let at = match &edit.id {
        Some(id) => scripts
            .iter()
            .position(|script| script.id == *id)
            .ok_or("This action is not there any more.")?,
        None => {
            scripts.push(new(new_id(config, projects, &edit.name))?);
            scripts.len() - 1
        }
    };
    let script = &mut scripts[at];
    script.name.clone_from(&edit.name);
    script.command.clone_from(&edit.command);
    script.icon = edit.icon;
    script.run_on_worktree_create = edit.on_worktree;
    script.r#async = (edit.on_worktree && edit.wait).then_some(false);
    script.run_on_settle = edit.on_settle.then_some(true);
    script.stop_on_settle = edit.stop_on_settle.then_some(true);
    script.preview_url.clone_from(&edit.preview);
    script.auto_open_preview = edit.preview.is_some().then_some(edit.open_preview);
    let id = script.id.clone();
    Ok((patch(config, project, &scripts)?, id))
}

/// The change that deletes a script.
///
/// # Errors
/// When the server's settings cannot be read back.
pub fn delete(
    config: &ServerConfig,
    project: Option<&ProjectShell>,
    id: &str,
) -> Result<ClientServerSettingsPatch, String> {
    let mut scripts = list(config, project).to_vec();
    scripts.retain(|script| script.id != id);
    patch(config, project, &scripts)
}

/// The change after which a project uses the list of every project.
///
/// # Errors
/// When the server's settings cannot be read back.
pub fn reset(
    config: &ServerConfig,
    project: &ProjectShell,
) -> Result<ClientServerSettingsPatch, String> {
    let mut own = overrides(config, project)?;
    own.remove("defaultProjectScripts");
    let own = if own.is_empty() {
        Value::Null
    } else {
        Value::Object(own)
    };
    read(&json!({ "projectSettingsOverrides": { project.id.as_str(): own } }))
}

/// Whether a list other than this one has the script, so that its shortcut is still used.
#[must_use]
pub fn elsewhere(
    config: &ServerConfig,
    projects: &Projects,
    project: Option<&ProjectShell>,
    id: &str,
) -> bool {
    let has = |scripts: &[ProjectScript]| scripts.iter().any(|script| script.id == id);
    (project.is_some() && has(&config.settings.default_project_scripts))
        || projects.values().any(|other| {
            project.is_none_or(|project| project.id != other.id)
                && own(config, other).is_some_and(has)
        })
}

fn new(id: String) -> Result<ProjectScript, String> {
    let script = json!({
        "id": id, "name": id, "command": id, "icon": "play", "runOnWorktreeCreate": false,
    });
    serde_json::from_value(script).map_err(|error| error.to_string())
}

fn overrides(
    config: &ServerConfig,
    project: &ProjectShell,
) -> Result<serde_json::Map<String, Value>, String> {
    let own = config.settings.project_settings_overrides.get(&project.id);
    let own = own.map(serde_json::to_value).transpose();
    match own.map_err(|error| error.to_string())? {
        Some(Value::Object(own)) => Ok(own),
        _ => Ok(serde_json::Map::new()),
    }
}

fn patch(
    config: &ServerConfig,
    project: Option<&ProjectShell>,
    scripts: &[ProjectScript],
) -> Result<ClientServerSettingsPatch, String> {
    let Some(project) = project else {
        return read(&json!({ "defaultProjectScripts": scripts }));
    };
    let id = project.id.as_str();
    if config.environment.capabilities.project_settings_overrides != Some(true) {
        return read(&json!({ "projectScriptOverrides": { id: scripts } }));
    }
    let mut own = overrides(config, project)?;
    own.insert("defaultProjectScripts".to_owned(), json!(scripts));
    read(&json!({ "projectSettingsOverrides": { id: own } }))
}

fn read(change: &Value) -> Result<ClientServerSettingsPatch, String> {
    vanish_contracts::json::from_str(&change.to_string()).map_err(|error| error.to_string())
}

/// An id from the name that no script of the server has.
fn new_id(config: &ServerConfig, projects: &Projects, name: &str) -> String {
    let settings = &config.settings;
    let taken = |id: &str| {
        let has = |scripts: &[ProjectScript]| scripts.iter().any(|script| script.id == id);
        has(&settings.default_project_scripts)
            || settings
                .project_settings_overrides
                .values()
                .any(|own| own.default_project_scripts.as_deref().is_some_and(has))
            || projects
                .values()
                .any(|project| has(scripts(config, project)))
    };
    let base = slug(name);
    if !taken(&base) {
        return base;
    }
    (2_u32..)
        .map(|n| {
            let end = format!("-{n}");
            let keep = base.len().min(LONGEST_ID - end.len());
            format!("{}{end}", &base[..keep])
        })
        .find(|id| !taken(id))
        .unwrap_or(base)
}

/// ASCII letters, digits and single hyphens.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for letter in name.trim().to_lowercase().chars() {
        if letter.is_ascii_alphanumeric() {
            slug.push(letter);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(LONGEST_ID);
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() { "script" } else { slug }.to_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn script(id: &str, worktree: bool, settle: bool) -> ProjectScript {
        let mut script = new(id.to_owned()).unwrap();
        script.run_on_worktree_create = worktree;
        script.run_on_settle = Some(settle);
        script
    }

    #[test]
    fn an_id_reads_like_the_name_and_fits_a_shortcut() {
        assert_eq!(slug("  Dev server (watch) "), "dev-server-watch");
        assert_eq!(slug("Ünï!"), "n");
        assert_eq!(slug("!!!"), "script");
        assert_eq!(
            slug("run the very long integration suite"),
            "run-the-very-long-integr"
        );
    }

    #[test]
    fn a_single_press_runs_a_script_that_does_not_run_by_itself() {
        let scripts = [
            script("setup", true, false),
            script("clean", false, true),
            script("dev", false, false),
        ];
        assert_eq!(primary(&scripts).unwrap().id, "dev");
        assert_eq!(primary(&scripts[..2]).unwrap().id, "setup");
        assert_eq!(primary(&scripts[1..2]), None);
    }

    #[test]
    fn a_declared_script_is_offered_until_the_list_has_its_name_or_its_command() {
        let file: Vec<VanishProjectFileScript> = serde_json::from_value(json!([
            { "name": "Dev", "command": "bun run dev" },
            { "name": "Start", "command": "other" },
            { "name": "Lint", "command": "bun run lint" },
        ]))
        .unwrap();
        let list = [script("dev", false, false), script("other", false, false)];
        let names: Vec<_> = declared(&file, &list)
            .into_iter()
            .map(|script| script.name.as_str())
            .collect();
        assert_eq!(names, ["Lint"]);
    }
}
