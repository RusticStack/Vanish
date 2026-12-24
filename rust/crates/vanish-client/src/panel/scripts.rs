//! The scripts of a project: what its settings say, and the change that saves one.
//!
//! A project has the scripts set for it, else those of every project. A script's id also names its
//! keyboard shortcut, so an id is used once per server.

use serde_json::{Value, json};
use vanish_contracts::{ClientServerSettingsPatch, ProjectScript, ServerConfig};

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
    pub on_worktree: bool,
    /// The agent waits until the script for a new worktree has ended.
    pub wait: bool,
    pub on_settle: bool,
    pub stop_on_settle: bool,
}

/// The scripts a project has, in order.
#[must_use]
pub fn scripts<'a>(config: &'a ServerConfig, project: &'a ProjectShell) -> &'a [ProjectScript] {
    let settings = &config.settings;
    let own = settings
        .project_settings_overrides
        .get(&project.id)
        .and_then(|own| own.default_project_scripts.as_deref());
    if let Some(own) = own {
        return own;
    }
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

/// The one a single press runs.
#[must_use]
pub fn primary(scripts: &[ProjectScript]) -> Option<&ProjectScript> {
    let settles = |script: &ProjectScript| script.run_on_settle == Some(true);
    scripts
        .iter()
        .find(|script| !script.run_on_worktree_create && !settles(script))
        .or_else(|| scripts.iter().find(|script| !settles(script)))
}

/// The change that saves a script. Fails for one that is not there any more.
pub fn save(
    config: &ServerConfig,
    projects: &Projects,
    project: &ProjectShell,
    edit: &Edit,
) -> Result<ClientServerSettingsPatch, String> {
    let mut list = scripts(config, project).to_vec();
    // One script at most runs for a new worktree, and one when a thread is settled.
    for other in &mut list {
        if edit.on_worktree {
            other.run_on_worktree_create = false;
        }
        if edit.on_settle && other.run_on_settle == Some(true) {
            other.run_on_settle = Some(false);
        }
    }
    let at = match &edit.id {
        Some(id) => list
            .iter()
            .position(|script| script.id == *id)
            .ok_or("This script is not there any more.")?,
        None => {
            list.push(new(new_id(config, projects, &edit.name))?);
            list.len() - 1
        }
    };
    let script = &mut list[at];
    script.name.clone_from(&edit.name);
    script.command.clone_from(&edit.command);
    script.run_on_worktree_create = edit.on_worktree;
    script.r#async = (edit.on_worktree && edit.wait).then_some(false);
    script.run_on_settle = edit.on_settle.then_some(true);
    script.stop_on_settle = edit.stop_on_settle.then_some(true);
    patch(config, project, &list)
}

/// The change that deletes a script.
pub fn delete(
    config: &ServerConfig,
    project: &ProjectShell,
    id: &str,
) -> Result<ClientServerSettingsPatch, String> {
    let mut list = scripts(config, project).to_vec();
    list.retain(|script| script.id != id);
    patch(config, project, &list)
}

fn new(id: String) -> Result<ProjectScript, String> {
    let script = json!({
        "id": id, "name": id, "command": id, "icon": "play", "runOnWorktreeCreate": false,
    });
    serde_json::from_value(script).map_err(|error| error.to_string())
}

fn patch(
    config: &ServerConfig,
    project: &ProjectShell,
    scripts: &[ProjectScript],
) -> Result<ClientServerSettingsPatch, String> {
    let id = project.id.as_str();
    let capable = config.environment.capabilities.project_settings_overrides == Some(true);
    let change = if capable {
        let own = config.settings.project_settings_overrides.get(&project.id);
        let mut own = own
            .map_or(Ok(json!({})), serde_json::to_value)
            .map_err(|error| error.to_string())?;
        if let Value::Object(own) = &mut own {
            own.insert("defaultProjectScripts".to_owned(), json!(scripts));
        }
        json!({ "projectSettingsOverrides": { id: own } })
    } else {
        json!({ "projectScriptOverrides": { id: scripts } })
    };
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
        let script = |id: &str, worktree: bool, settle: bool| {
            let mut script = new(id.to_owned()).unwrap();
            script.run_on_worktree_create = worktree;
            script.run_on_settle = Some(settle);
            script
        };
        let scripts = [
            script("setup", true, false),
            script("clean", false, true),
            script("dev", false, false),
        ];
        assert_eq!(primary(&scripts).unwrap().id, "dev");
        assert_eq!(primary(&scripts[..2]).unwrap().id, "setup");
        assert_eq!(primary(&scripts[1..2]), None);
    }
}
