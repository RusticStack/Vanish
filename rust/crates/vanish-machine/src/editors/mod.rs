//! Opening files and folders in the editors and the file manager of this computer.

mod args;
mod file_manager;
mod find;
mod table;

use std::path::Path;
use std::time::Duration;

use serde_json::Value;
#[cfg(windows)]
use vanish_contracts::ExternalLauncherNoDesktopSessionError;
use vanish_contracts::{
    EditorId, ExternalLauncherBrowserSpawnError, ExternalLauncherCommandNotFoundError,
    ExternalLauncherEditorSpawnError,
    ExternalLauncherRevealTargetMissingError, ExternalLauncherUnsupportedEditorError,
    ExternalLauncherUnsupportedTargetError, FileManagerRevealKind, LaunchEditorInput,
    ShellOpenInEditorError as Error,
};

use crate::cached::Cached;
use crate::env::HostEnv;
use crate::launch::{self, Launch};
use table::{EDITORS, Style};

const FRESH_FOR: Duration = Duration::from_secs(60);

/// What the server config tells the clients.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstalledEditors {
    pub editors: Vec<EditorId>,
    /// `None` where files cannot be shown in a file manager.
    pub reveal_kind: Option<FileManagerRevealKind>,
}

/// The editors of this computer. Clones share one lookup.
#[derive(Clone)]
pub struct Editors {
    installed: Cached<InstalledEditors>,
}

impl Default for Editors {
    fn default() -> Self {
        Self::new()
    }
}

impl Editors {
    #[must_use]
    pub fn new() -> Self {
        let installed = Cached::new(FRESH_FOR, || async {
            tokio::task::spawn_blocking(look_up)
                .await
                .unwrap_or_default()
        });
        Self { installed }
    }

    /// Answers at once from the last lookup and renews one older than a minute in the background.
    /// Only the first call waits.
    pub async fn installed(&self) -> InstalledEditors {
        self.installed.read().await
    }

    /// Waits for the renewal, for a caller that was given an old answer.
    pub async fn installed_now(&self) -> InstalledEditors {
        self.installed.settled().await
    }

    /// Opens or reveals a path (`shell.openInEditor`).
    ///
    /// # Errors
    /// The editor is not installed, the path cannot be passed to it or it did not start.
    pub async fn open(&self, input: LaunchEditorInput) -> Result<(), Error> {
        let (editor, target) = (input.editor, input.cwd.clone());
        let plan = tokio::task::spawn_blocking(move || plan(&input, &editor_env())).await;
        let plan =
            plan.map_err(|error| spawn_error(editor, &target, &Launch::default(), &error))?;
        match plan? {
            Plan::Launch(program) => start(editor, &target, program),
            Plan::FileManager(action) => file_manager::perform(action).await,
        }
    }

    /// Opens a web address in the default browser.
    ///
    /// # Errors
    /// The browser, or the program that finds it, did not start.
    pub async fn open_url(&self, url: &str) -> Result<(), ExternalLauncherBrowserSpawnError> {
        file_manager::open_url(url).await
    }
}

fn look_up() -> InstalledEditors {
    let env = editor_env();
    let file_manager = file_manager::opener(&env);
    let has = |editor: &&table::Editor| match editor.style {
        Style::FileManager => file_manager.is_some(),
        _ => find::find(editor, &env).is_some(),
    };
    InstalledEditors {
        editors: EDITORS.iter().filter(has).map(|editor| editor.id).collect(),
        reveal_kind: file_manager.map(|opener| opener.reveal_kind(&env)),
    }
}

/// A server started at boot has no display of its own; windows open on the user's session.
fn editor_env() -> HostEnv {
    let mut env = HostEnv::current();
    if !cfg!(windows) && !env.has_display() {
        env.0.extend(file_manager::session_display());
    }
    env
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Launch(Launch),
    FileManager(file_manager::Action),
}

fn plan(input: &LaunchEditorInput, env: &HostEnv) -> Result<Plan, Error> {
    let editor_id = input.editor;
    let unsupported = || {
        Error::ExternalLauncherUnsupportedEditorError(ExternalLauncherUnsupportedEditorError {
            tag: Default::default(),
            editor: editor_id,
        })
    };
    let editor = table::get(editor_id).ok_or_else(unsupported)?;
    let target = env.expand_home(&input.cwd);
    if editor.style == Style::FileManager {
        let opener = file_manager::opener(env).ok_or_else(unsupported)?;
        let has_position = input.position.is_some();
        let reveal = input.reveal == Some(true);
        return file_manager::plan(&target, has_position, reveal, opener, env)
            .map(Plan::FileManager);
    }
    let program = find::find(editor, env).ok_or_else(|| {
        Error::ExternalLauncherCommandNotFoundError(ExternalLauncherCommandNotFoundError {
            tag: Default::default(),
            editor: editor_id,
            command: editor
                .commands
                .first()
                .copied()
                .unwrap_or_default()
                .to_owned(),
        })
    })?;
    let mut position = input.position.clone();
    if editor_id == EditorId::Zed
        && let Some(position) = &mut position
        && args::zed_would_misread(&target, position)
    {
        position.line = None;
    }
    let is_folder = editor.style == Style::Goto && Path::new(&target).is_dir();
    let project_root = input
        .project_root
        .as_deref()
        .map(|root| env.expand_home(root));
    let mut args: Vec<String> = program.args.iter().map(|&arg| arg.to_owned()).collect();
    args.extend(args::arguments(
        editor.style,
        &target,
        is_folder,
        project_root.as_deref(),
        position.as_ref(),
    ));
    if is_unsafe_for_script(&program.path, &args) {
        return Err(Error::ExternalLauncherUnsupportedTargetError(
            ExternalLauncherUnsupportedTargetError {
                tag: Default::default(),
                editor: editor_id,
            },
        ));
    }
    let display = file_manager::display_of(env);
    Ok(Plan::Launch(Launch {
        program: program.path,
        args,
        env: display,
    }))
}

/// The standard library escapes arguments for a batch file, but the file itself passes them on
/// with `%*`, where a quote or a line break would end the argument.
fn is_unsafe_for_script(program: &Path, args: &[String]) -> bool {
    let is_script = program
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    is_script
        && args
            .iter()
            .any(|arg| arg.contains(|c: char| c == '"' || c.is_ascii_control()))
}

fn start(editor: EditorId, target: &str, program: Launch) -> Result<(), Error> {
    launch::start(&program).map_err(|error| spawn_error(editor, target, &program, &error))
}

fn spawn_error(
    editor: EditorId,
    target: &str,
    program: &Launch,
    cause: &dyn std::fmt::Display,
) -> Error {
    Error::ExternalLauncherEditorSpawnError(ExternalLauncherEditorSpawnError {
        tag: Default::default(),
        command: program.program.to_string_lossy().into_owned(),
        args: program.args.clone(),
        cause: Value::String(cause.to_string()),
        editor,
        target: target.to_owned(),
    })
}

#[cfg(windows)]
fn no_desktop(target: &str) -> Error {
    Error::ExternalLauncherNoDesktopSessionError(ExternalLauncherNoDesktopSessionError {
        tag: Default::default(),
        editor: EditorId::FileManager,
        target: target.to_owned(),
    })
}

fn target_missing(target: &str) -> Error {
    Error::ExternalLauncherRevealTargetMissingError(ExternalLauncherRevealTargetMissingError {
        tag: Default::default(),
        editor: EditorId::FileManager,
        target: target.to_owned(),
    })
}

#[cfg(test)]
#[cfg(windows)]
mod tests {
    use super::*;
    use vanish_contracts::LaunchEditorInputPosition;

    fn input(editor: EditorId, cwd: &str) -> LaunchEditorInput {
        LaunchEditorInput {
            cwd: cwd.to_owned(),
            editor,
            position: None,
            project_root: None,
            reveal: None,
        }
    }

    #[test]
    fn a_path_that_could_break_out_of_the_batch_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["code.cmd", "zed.exe"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let env = HostEnv([("PATH".to_owned(), dir.path().to_string_lossy().into_owned())].into());
        let bad = "C:\\a\" & calc & \".ts";
        let plan_for = |editor, cwd: &str| plan(&input(editor, cwd), &env);
        assert!(matches!(
            plan_for(EditorId::Vscode, bad),
            Err(Error::ExternalLauncherUnsupportedTargetError(_))
        ));
        // A program started without cmd.exe takes any argument.
        assert!(plan_for(EditorId::Zed, bad).is_ok());
        assert!(matches!(
            plan_for(EditorId::Webstorm, "C:\\a.ts"),
            Err(Error::ExternalLauncherCommandNotFoundError(e)) if e.command == "webstorm"
        ));

        let mut positioned = input(EditorId::Vscode, "C:\\a & b.ts");
        positioned.position = Some(LaunchEditorInputPosition {
            line: Some(3),
            column: None,
        });
        let Ok(Plan::Launch(program)) = plan(&positioned, &env) else {
            panic!("a program");
        };
        assert_eq!(program.args, ["--goto", "C:\\a & b.ts:3"]);
        assert!(program.program.ends_with("code.cmd") || program.program.ends_with("code.CMD"));
    }
}
