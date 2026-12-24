//! Which script a project runs, and the variables it gets.

use std::collections::BTreeMap;

use vanish_contracts::{
    AuthMcpClientAccess, OrchestrationV2LinkOrigin, ProjectId, ProjectScript, ServerSettings,
};

/// The scripts of a project: its own settings, else those of the project, else the defaults.
#[must_use]
pub fn resolve_scripts<'a>(
    settings: &'a ServerSettings,
    project: &ProjectId,
    scripts: &'a [ProjectScript],
) -> &'a [ProjectScript] {
    let defaults = &settings.default_project_scripts;
    let overridden = settings
        .project_settings_overrides
        .get(project)
        .and_then(|overrides| overrides.default_project_scripts.as_deref());
    if let Some(overridden) = overridden {
        return overridden;
    }
    if settings.project_settings_folded {
        return defaults;
    }
    match settings.project_script_overrides.get(project) {
        Some(Some(own)) => own,
        None if !scripts.is_empty() => scripts,
        _ => defaults,
    }
}

#[must_use]
pub fn setup_script(scripts: &[ProjectScript]) -> Option<&ProjectScript> {
    scripts.iter().find(|script| script.run_on_worktree_create)
}

#[must_use]
pub fn settle_script(scripts: &[ProjectScript]) -> Option<&ProjectScript> {
    scripts
        .iter()
        .find(|script| script.run_on_settle == Some(true))
}

/// The variables that tell a project script where it runs.
#[must_use]
pub fn runtime_env(project_root: &str, worktree: Option<&str>) -> BTreeMap<String, String> {
    let mut env = BTreeMap::from([("VANISH_PROJECT_ROOT".to_owned(), project_root.to_owned())]);
    if let Some(worktree) = worktree.filter(|path| !path.is_empty()) {
        env.insert("VANISH_WORKTREE_PATH".to_owned(), worktree.to_owned());
    }
    env
}

/// A command as it is typed into a shell. The leading space keeps the first line out of the
/// history of Bash, zsh and fish. Lines end in CR, the byte Enter sends: PSReadLine does not run
/// a line on a typed LF.
#[must_use]
pub fn terminal_input(command: &str) -> String {
    format!(" {}\r", with_returns(command))
}

/// Line ends as CR; a lone CR stays.
pub(crate) fn with_returns(command: &str) -> String {
    command.replace("\r\n", "\n").replace('\n', "\r")
}

/// Whether a thread was started from outside with less than full access. Such a thread does not
/// run the project's scripts: they are the user's own code.
#[must_use]
pub fn is_fenced(origin: &OrchestrationV2LinkOrigin) -> bool {
    origin.access != Some(AuthMcpClientAccess::FullAccess) && origin.adopted.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(id: &str) -> ProjectScript {
        ProjectScript {
            id: id.to_owned(),
            name: id.to_owned(),
            command: "true".to_owned(),
            icon: vanish_contracts::ProjectScriptIcon::Play,
            run_on_worktree_create: false,
            run_on_settle: None,
            stop_on_settle: None,
            r#async: None,
            preview_url: None,
            auto_open_preview: None,
        }
    }

    #[test]
    fn the_projects_own_scripts_win_until_settings_are_folded() {
        let project = ProjectId::new("project-1".to_owned()).unwrap();
        let own = [script("own")];
        let mut settings = ServerSettings {
            default_project_scripts: vec![script("default")],
            ..ServerSettings::default()
        };
        let resolved = |settings: &ServerSettings, own: &[ProjectScript]| {
            resolve_scripts(settings, &project, own)
                .first()
                .map(|script| script.id.clone())
                .unwrap()
        };
        assert_eq!(resolved(&settings, &own), "own");
        assert_eq!(resolved(&settings, &[]), "default");
        settings
            .project_script_overrides
            .insert(project.clone(), None);
        assert_eq!(resolved(&settings, &own), "default");
        settings
            .project_script_overrides
            .insert(project.clone(), Some(vec![script("override")]));
        assert_eq!(resolved(&settings, &own), "override");
        settings.project_settings_folded = true;
        assert_eq!(resolved(&settings, &own), "default");
    }
}
