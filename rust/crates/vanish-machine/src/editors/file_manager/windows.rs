//! Explorer, or the file manager that replaced it.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use vanish_contracts::{EditorId, ExternalLauncherBrowserSpawnError, FileManagerRevealKind};

use super::super::{Error, no_desktop, spawn_error, target_missing};
use super::{browser_error, is_web_address, literal_target, may_exist};
use crate::env::HostEnv;
use crate::launch::{self, Launch};
use crate::sys;

/// A shell extension or a network path can hold an open up for good.
const OPEN_LIMIT: Duration = Duration::from_secs(5);
/// What Windows registers for its own Explorer.
const EXPLORER_DELEGATE: &str = "{11dbb47c-a525-400b-9e80-a54615a090c0}";

pub(crate) struct Opener;

impl Opener {
    pub(crate) fn reveal_kind(&self, _env: &HostEnv) -> FileManagerRevealKind {
        FileManagerRevealKind::FileExplorer
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Open(String),
    Reveal(String),
}

pub(crate) fn opener(env: &HostEnv) -> Option<Opener> {
    env.find("explorer").map(|_| Opener)
}

pub(crate) fn session_display() -> Vec<(String, String)> {
    Vec::new()
}

pub(crate) fn display_of(_env: &HostEnv) -> Vec<(String, String)> {
    Vec::new()
}

/// Git Bash, which runs an agent's commands, prints `C:\x` as `/c/x`.
fn from_git_bash(path: &str) -> String {
    let mut chars = path.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some('/'), Some(drive), Some('/') | None) if drive.is_ascii_alphabetic() => {
            format!("{}:/{}", drive.to_ascii_uppercase(), chars.as_str())
        }
        _ => path.to_owned(),
    }
}

pub(crate) fn plan(
    target: &str,
    has_position: bool,
    reveal: bool,
    _opener: Opener,
    _env: &HostEnv,
) -> Result<Action, Error> {
    let path = literal_target(&from_git_bash(target), has_position).replace('/', "\\");
    if !reveal {
        return Ok(Action::Open(path));
    }
    // Explorer answers a missing path by opening its default folder.
    if !may_exist(&path) {
        return Err(target_missing(target));
    }
    if sys::is_service_session() {
        return Err(no_desktop(&path));
    }
    Ok(Action::Reveal(path))
}

pub(crate) async fn perform(action: Action) -> Result<(), Error> {
    let target = match action {
        Action::Open(target) => {
            return shell_open(&target).await.map_err(|error| {
                let program = Launch {
                    program: PathBuf::from("explorer"),
                    args: vec![target.clone()],
                    env: Vec::new(),
                };
                spawn_error(EditorId::FileManager, &target, &program, &error)
            });
        }
        Action::Reveal(target) => target,
    };
    let parent = Path::new(&target).parent().unwrap_or(Path::new(&target));
    let parent = parent.to_string_lossy().into_owned();
    // A replacement cannot select a file, so it opens the folder. If it fails, Explorer remains.
    if is_replaced("Folder") || is_replaced(folder_class(&parent)) {
        match shell_open(&parent).await {
            Ok(()) => return Ok(()),
            Err(error) => tracing::warn!(%error, "the file manager did not open the folder"),
        }
    }
    let windows = HostEnv::current();
    let windows = windows.get("SYSTEMROOT").unwrap_or("C:\\Windows");
    let program = Launch {
        program: Path::new(windows).join("explorer.exe"),
        args: vec![format!("/select,\"{target}\"")],
        env: Vec::new(),
    };
    launch::start_verbatim(&program)
        .map_err(|error| spawn_error(EditorId::FileManager, &target, &program, &error))
}

/// Opens a path or an address as a double click would. One that does not answer in time counts as
/// opened: it may still finish.
async fn shell_open(target: &str) -> io::Result<()> {
    let (done, answer) = tokio::sync::oneshot::channel();
    let opened = target.to_owned();
    // Its own thread, because the call can hang and needs COM set up for the thread.
    std::thread::Builder::new()
        .name("vanish-shell-open".to_owned())
        .spawn(move || done.send(sys::shell_open(&opened)))?;
    match tokio::time::timeout(OPEN_LIMIT, answer).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(io::Error::other("the shell did not answer")),
        Err(_) => {
            tracing::warn!("opening in the file manager took too long");
            Ok(())
        }
    }
}

fn folder_class(folder: &str) -> &'static str {
    match folder.as_bytes() {
        [letter, b':', b'\\'] if letter.is_ascii_alphabetic() => "Drive",
        _ => "Directory",
    }
}

/// Whether another file manager took over this class of folder. An unreadable registry counts as
/// a stock Windows.
fn is_replaced(class: &str) -> bool {
    let shell = format!("{class}\\shell");
    let Some(verb) = sys::classes_root(&shell, "") else {
        return false;
    };
    if verb.is_empty() || verb.eq_ignore_ascii_case("none") {
        return false;
    }
    let command = format!("{shell}\\{verb}\\command");
    let delegate = sys::classes_root(&command, "DelegateExecute");
    let explorer = delegate.is_some_and(|id| id.eq_ignore_ascii_case(EXPLORER_DELEGATE))
        || sys::classes_root(&command, "").is_some_and(|command| runs_explorer(&command));
    !explorer
}

fn runs_explorer(command: &str) -> bool {
    let command = command.trim_start().to_lowercase();
    let command = command.strip_prefix('"').unwrap_or(&command);
    command.match_indices("explorer.exe").any(|(at, name)| {
        let before = &command[..at];
        let after = command[at + name.len()..].chars().next();
        (before.is_empty() || before.ends_with(['\\', '/']))
            && !before.contains('"')
            && after.is_none_or(|c| c == '"' || c.is_whitespace())
    })
}

pub(crate) async fn open_url(url: &str) -> Result<(), ExternalLauncherBrowserSpawnError> {
    let program = Launch {
        program: PathBuf::from("explorer"),
        args: vec![url.to_owned()],
        env: Vec::new(),
    };
    if !is_web_address(url) {
        return Err(browser_error(url, &program, &"not a web address"));
    }
    shell_open(url)
        .await
        .map_err(|error| browser_error(url, &program, &error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replacement_is_told_from_explorer() {
        for stock in [
            "C:\\Windows\\Explorer.exe",
            "\"C:\\Windows\\explorer.exe\" /idlist,%I,%L",
            "explorer.exe %1",
        ] {
            assert!(runs_explorer(stock), "{stock}");
        }
        for other in [
            "\"C:\\Tools\\fm.exe\" \"explorer.exe\"",
            "C:\\Tools\\myexplorer.exe",
            "\"C:\\explorer.exe.d\\fm.exe\"",
        ] {
            assert!(!runs_explorer(other), "{other}");
        }
        assert_eq!(
            (folder_class("C:\\"), folder_class("C:\\a")),
            ("Drive", "Directory")
        );
    }

    #[test]
    fn the_target_is_the_file_an_agent_named() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.js");
        std::fs::write(&file, "").unwrap();
        let file = file.to_string_lossy().into_owned();
        let plan = |target: &str, reveal| plan(target, false, reveal, Opener, &HostEnv::default());
        assert_eq!(
            plan(&format!("{file}:12:3"), false),
            Ok(Action::Open(file.clone()))
        );
        let bash = format!(
            "/{}/{}",
            file[..1].to_lowercase(),
            file[3..].replace('\\', "/")
        );
        assert_eq!(plan(&bash, false), Ok(Action::Open(file.clone())));
        let missing = format!("{file}.gone");
        assert!(matches!(
            plan(&missing, true),
            Err(Error::ExternalLauncherRevealTargetMissingError(e)) if e.target == missing
        ));
    }
}
