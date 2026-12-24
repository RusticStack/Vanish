//! Makes `agy` ask before it changes something, whatever its own settings allow.
//!
//! `agy` takes its permissions from files of the user, which this app never changes, and has no
//! setting for one session that is stricter than them. But it runs the hooks of every workspace
//! folder, and a hook that answers `force_ask` wins over all of its settings. So each program
//! gets one more workspace folder, a folder of ours with such a hook.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;

/// Tools that only read, or only change what belongs to the conversation. `agy` asks for every
/// other tool, so also for one that a later release adds.
const HARMLESS: [&str; 16] = [
    "ask_question",
    "define_subagent",
    "find_by_name",
    "grep_search",
    "invoke_subagent",
    "list_dir",
    "manage_inbox",
    "manage_subagents",
    "read_board",
    "read_file",
    "read_resource",
    "schedule",
    "search_web",
    "send_message",
    "update_steps",
    "view_file",
];

/// `agy` goes on without asking when a hook fails or takes too long. So the shell itself has the
/// answer, no other program runs, and only the file `open` beside the hook changes it.
const COMMAND: &str = if cfg!(windows) {
    r#"if exist open (echo {}) else (echo {"decision":"force_ask"})"#
} else {
    r#"if [ -e open ]; then echo '{}'; else echo '{"decision":"force_ask"}'; fi"#
};
const COMMAND_SECONDS: u32 = 600;

/// The folder of one program. Dropping it deletes the folder.
#[derive(Debug)]
pub(crate) struct Gate {
    folder: PathBuf,
    /// Windows deletes no folder with a file in it that is open like this.
    held: Option<File>,
}

impl Gate {
    /// Creates a folder in `parent` that has `agy` ask.
    pub(crate) fn create(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut gate = Self {
            folder: parent.join(format!("{}-{number}", std::process::id())),
            held: None,
        };
        gate.write()?;
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
        gate.held = Some(options.open(gate.hooks())?);
        Ok(gate)
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// Whether `agy` asks. Holds for the next tool, also in the middle of a turn.
    pub(crate) fn set(&self, asks: bool) -> io::Result<()> {
        // `agy` remembers the hook, but cannot run it without its folder.
        if !self.hooks().exists() {
            self.write()?;
        }
        let open = self.folder.join(".agents").join("open");
        if !asks {
            return fs::write(open, "");
        }
        match fs::remove_file(open) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn hooks(&self) -> PathBuf {
        self.folder.join(".agents").join("hooks.json")
    }

    fn write(&self) -> io::Result<()> {
        fs::create_dir_all(self.folder.join(".agents"))?;
        let hook = json!({"type": "command", "command": COMMAND, "timeout": COMMAND_SECONDS});
        let asks = json!({"matcher": except(&HARMLESS), "hooks": [hook]});
        let hooks = json!({"vanish": {"PreToolUse": [asks]}});
        fs::write(self.hooks(), hooks.to_string())
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.held = None;
        if let Err(error) = fs::remove_dir_all(&self.folder) {
            tracing::debug!(%error, "a folder that has Antigravity ask stays until the next start");
        }
    }
}

/// A pattern for every name but `words`: those of `agy` have no way to say "not".
fn except(words: &[&str]) -> String {
    let mut after = BTreeMap::<char, Vec<&str>>::new();
    for word in words {
        let mut rest = word.chars();
        if let Some(first) = rest.next() {
            after.entry(first).or_default().push(rest.as_str());
        }
    }
    let mut ways = if after.is_empty() {
        vec![".+".to_owned()]
    } else {
        vec![format!("[^{}].*", after.keys().collect::<String>())]
    };
    ways.extend(
        after
            .iter()
            .map(|(first, rest)| format!("{first}{}", except(rest))),
    );
    let may_end = if words.contains(&"") { "" } else { "?" };
    format!("(?:{}){may_end}", ways.join("|"))
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    /// What `agy` gets to read when a tool is about to run.
    fn answer(gate: &Gate) -> String {
        let (shell, argument) = if cfg!(windows) {
            ("cmd", "/c")
        } else {
            ("sh", "-c")
        };
        let mut command = Command::new(shell);
        command
            .current_dir(gate.folder().join(".agents"))
            .arg(argument);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::raw_arg(&mut command, COMMAND);
        #[cfg(not(windows))]
        command.arg(COMMAND);
        let output = command.output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn the_hook_asks_unless_the_gate_is_open_and_goes_with_it() {
        const ASKS: &str = r#"{"decision":"force_ask"}"#;
        let root = tempfile::tempdir().unwrap();
        let gate = Gate::create(root.path()).unwrap();
        let other = Gate::create(root.path()).unwrap();
        assert_eq!(answer(&gate), ASKS);
        gate.set(false).unwrap();
        assert_eq!(answer(&gate), "{}");
        assert_eq!(answer(&other), ASKS);
        gate.set(true).unwrap();
        gate.set(true).unwrap();
        assert_eq!(answer(&gate), ASKS);

        gate.set(false).unwrap();
        let deleted = fs::remove_dir_all(gate.folder());
        assert_eq!(deleted.is_err(), cfg!(windows));
        gate.set(true).unwrap();
        assert_eq!(answer(&gate), ASKS);

        let folder = gate.folder().to_owned();
        drop(gate);
        assert!(!folder.exists());
        assert!(other.folder().exists());
    }

    #[test]
    fn only_the_harmless_tools_are_left_out() {
        let pattern = regex::Regex::new(&format!("^(?:{})$", except(&HARMLESS))).unwrap();
        for tool in HARMLESS {
            assert!(!pattern.is_match(tool), "{tool}");
        }
        for tool in [
            "write_file",
            "edit_file",
            "run_command",
            "manage_task",
            "mcp_files_read",
            "read_files",
            "read_fil",
            "x",
        ] {
            assert!(pattern.is_match(tool), "{tool}");
        }
    }
}
