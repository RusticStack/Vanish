//! `vanish app`: a folder in the app of this computer.

use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};

use super::args::{Args, Command, maybe};
use super::folders::typed;
use super::{Failure, Outcome, say};

pub(super) const COMMANDS: &[Command] = &[Command {
    name: "app",
    about: "Open a folder in the app, as `vanish FOLDER` does",
    words: &[maybe("path", "The folder (default: the one you are in)")],
    options: &[],
    run: |args| Box::pin(open(args)),
}];

/// Whether a first word names a folder and not a command.
pub(crate) fn is_folder(word: &str) -> bool {
    let is_path = matches!(word, "." | ".." | "~") || word.contains(['/', '\\']);
    is_path || Path::new(word).is_dir()
}

/// The app that brought this program: it stands one folder above, on Linux two.
fn app() -> Option<PathBuf> {
    let own = std::env::current_exe().ok()?.canonicalize().ok()?;
    let name = if cfg!(windows) {
        "Vanish.exe"
    } else {
        "Vanish"
    };
    own.ancestors()
        .skip(2)
        .take(2)
        .map(|folder| folder.join(name))
        .find(|app| app.is_file())
        .map(|app| dunce::simplified(&app).to_owned())
}

async fn open(args: &Args) -> Outcome {
    let remote = ["SSH_CONNECTION", "SSH_TTY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some());
    if remote {
        return Err(Failure::new(
            "This terminal runs on another computer over SSH, and the app would open there. Open the \
             folder from the app on your own computer.",
        ));
    }
    let path = typed(args.maybe("path").unwrap_or("."))?;
    if !Path::new(&path).is_dir() {
        return Err(Failure::new(format!("There is no folder {path}.")));
    }
    let app = app().ok_or_else(|| {
        Failure::new(
            "The Vanish app is not installed beside this program. Only the app opens folders.",
        )
    })?;
    let mut start = Process::new(&app);
    start
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    start
        .spawn()
        .map_err(|error| Failure::new(format!("Could not start {}: {error}", app.display())))?;
    say(format!("Opened {path} in Vanish."));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_folder;

    #[test]
    fn folders_are_told_from_commands() {
        for word in [".", "..", "~", "./x", "C:\\work", "~/work", "src"] {
            assert!(is_folder(word), "{word}");
        }
        for word in ["serve", "thread", "--help", "nothing-here"] {
            assert!(!is_folder(word), "{word}");
        }
    }
}
