//! The command line and environment of `codex app-server`.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

/// Overrides the configured launch arguments when set.
const LAUNCH_ARGS_ENV: &str = "T3CODE_CODEX_LAUNCH_ARGS";
/// Codex sends this as its originator; we are identified by `clientInfo` only.
const ORIGINATOR_ENV: &str = "CODEX_INTERNAL_ORIGINATOR_OVERRIDE";
/// Strict config rejects `thread_unload_delay_secs` before this version.
const UNLOAD_DELAY_SINCE: (u64, u64, u64) = (0, 154, 0);

/// How to start one app-server process.
#[derive(Clone)]
pub struct Launch {
    /// Program name or path of the official Codex CLI.
    pub binary: String,
    /// `CODEX_HOME`, when the user configured one. Codex alone reads its contents.
    pub home: Option<PathBuf>,
    /// The user's extra arguments, as one shell-like string.
    pub launch_args: String,
    /// The process working directory.
    pub cwd: PathBuf,
    /// Variables added to the inherited environment.
    pub env: Vec<(String, String)>,
    /// Nothing is inherited: `env` is the whole environment. What this process was started with
    /// can name another `CODEX_HOME`.
    pub clear_env: bool,
    /// The installed CLI version, needed only with `--strict-config`.
    pub version: Option<String>,
    /// Config settings (`key=value`) this app requires. They follow the user's arguments.
    pub overrides: Vec<String>,
    /// Starts the app-server in place of the program itself: a command that ends with the program,
    /// such as one that puts it in a control group.
    pub launcher: Vec<String>,
}

/// Values in `env` may be secrets, so only their names are printed.
impl fmt::Debug for Launch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.env.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("Launch")
            .field("binary", &self.binary)
            .field("home", &self.home)
            .field("launch_args", &self.launch_args)
            .field("cwd", &self.cwd)
            .field("env", &names)
            .field("clear_env", &self.clear_env)
            .field("version", &self.version)
            .field("overrides", &self.overrides)
            .field("launcher", &self.launcher)
            .finish()
    }
}

impl Launch {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            binary: "codex".to_owned(),
            home: None,
            launch_args: String::new(),
            cwd: cwd.into(),
            env: Vec::new(),
            clear_env: false,
            version: None,
            overrides: Vec::new(),
            launcher: Vec::new(),
        }
    }

    pub fn variable(&self, name: &str) -> Option<OsString> {
        self.env
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into())
            .or_else(|| std::env::var_os(name).filter(|_| !self.clear_env))
    }

    /// The program, found on the `PATH` it is started with.
    #[must_use]
    pub fn executable(&self) -> PathBuf {
        resolve(&self.binary, self.variable("PATH").as_deref())
    }

    /// The user's extra arguments, split.
    #[must_use]
    pub fn user_arguments(&self) -> Vec<String> {
        let override_args = self
            .variable(LAUNCH_ARGS_ENV)
            .and_then(|value| value.into_string().ok())
            .filter(|value| !value.trim().is_empty());
        tokenize(override_args.as_deref().unwrap_or(&self.launch_args))
    }

    /// Changes to the inherited environment, in order; `None` removes the variable.
    #[must_use]
    pub fn environment(&self) -> Vec<(OsString, Option<OsString>)> {
        let mut changes: Vec<(OsString, Option<OsString>)> = self
            .env
            .iter()
            .map(|(name, value)| (name.into(), Some(value.into())))
            .collect();
        changes.push((ORIGINATOR_ENV.into(), None));
        if let Some(home) = &self.home {
            changes.push(("CODEX_HOME".into(), Some(expand_home(home).into())));
        }
        changes
    }

    /// The arguments of `codex app-server` after the program name.
    pub fn arguments(&self) -> Vec<String> {
        let tokens = self.user_arguments();
        let set_unload_delay = !tokens.iter().any(|token| token == "--strict-config")
            || self
                .version
                .as_deref()
                .is_some_and(|version| at_least(version, UNLOAD_DELAY_SINCE));
        let mut args = vec!["app-server".to_owned()];
        if set_unload_delay {
            args.extend(["-c".to_owned(), "thread_unload_delay_secs=0".to_owned()]);
        }
        args.extend(tokens);
        for setting in &self.overrides {
            args.extend(["-c".to_owned(), setting.clone()]);
        }
        args
    }

    pub(crate) fn command(&self) -> Command {
        match self.launcher.split_first() {
            Some((first, rest)) => {
                self.start(first.as_ref(), rest.iter().cloned().chain(self.arguments()))
            }
            None => self.program(self.arguments()),
        }
    }

    /// Another command of the same program for the same account, such as `--version`. Its
    /// standard streams are piped and it is killed when dropped.
    pub fn program<I: IntoIterator<Item = S>, S: AsRef<OsStr>>(&self, arguments: I) -> Command {
        self.start(self.executable().as_ref(), arguments)
    }

    fn start<I: IntoIterator<Item = S>, S: AsRef<OsStr>>(
        &self,
        program: &OsStr,
        arguments: I,
    ) -> Command {
        let mut command = Command::new(program);
        command
            .args(arguments)
            .current_dir(&self.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if self.clear_env {
            command.env_clear();
        }
        for (name, value) in self.environment() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        hide_window(&mut command);
        command
    }
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_command: &mut Command) {}

/// Finds a bare program name on `PATH`. Windows installs Codex as a `.cmd` shim.
#[cfg(windows)]
fn resolve(binary: &str, path: Option<&OsStr>) -> PathBuf {
    let plain = PathBuf::from(binary);
    if plain.components().count() != 1 || plain.extension().is_some() {
        return plain;
    }
    let extensions = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    path.map(std::env::split_paths)
        .into_iter()
        .flatten()
        .flat_map(|directory| {
            extensions
                .split(';')
                .filter(|extension| !extension.is_empty())
                .map(move |extension| directory.join(format!("{binary}{extension}")))
        })
        .find(|candidate| candidate.is_file())
        .unwrap_or(plain)
}

#[cfg(not(windows))]
fn resolve(binary: &str, _path: Option<&OsStr>) -> PathBuf {
    PathBuf::from(binary)
}

fn expand_home(path: &Path) -> PathBuf {
    let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    match (path.strip_prefix("~"), std::env::var_os(variable)) {
        (Ok(rest), Some(home)) => Path::new(&home).join(rest),
        _ => path.to_owned(),
    }
}

/// Whether a release version is at least `minimum`. A prerelease sorts below its release.
#[must_use]
pub fn at_least(version: &str, minimum: (u64, u64, u64)) -> bool {
    let (release, prerelease) = match version.split_once('-') {
        Some((release, _)) => (release, true),
        None => (version, false),
    };
    let mut parts = release.split('.').map(|part| part.parse::<u64>().ok());
    let (Some(Some(major)), Some(Some(minor)), Some(Some(patch))) =
        (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let found = (major, minor, patch);
    found > minimum || (found == minimum && !prerelease)
}

/// Splits launch arguments the way a shell would, without expanding anything.
#[must_use]
pub fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut quoted = false;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(open) if c == open => {
                quote = None;
                quoted = true;
            }
            Some('"') if c == '\\' => {
                match chars.next_if(|next| matches!(next, '"' | '\\' | '$' | '`')) {
                    Some(next) => current.push(next),
                    None => current.push(c),
                }
            }
            Some(_) => current.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                quoted = true;
            }
            None if c.is_ascii_whitespace() || c == '\u{b}' => {
                if !current.is_empty() || quoted {
                    tokens.push(std::mem::take(&mut current));
                    quoted = false;
                }
            }
            None if c == '\\' => {
                match chars.next_if(|&next| next.is_whitespace() || next == '"' || next == '\'') {
                    Some(next) => current.push(next),
                    None => current.push(c),
                }
            }
            None => current.push(c),
        }
    }
    if !current.is_empty() || quoted {
        tokens.push(current);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_args_keep_quoted_tokens() {
        assert_eq!(
            tokenize(r#"-c model="gpt 5" --x '' a\ b "q\"q\n" C:\dir"#),
            ["-c", "model=gpt 5", "--x", "", "a b", "q\"q\\n", "C:\\dir"]
        );
    }

    #[tokio::test]
    async fn a_whole_environment_lets_nothing_else_in() {
        let mut launch = Launch::new(".");
        let (program, arguments): (_, &[&str]) = if cfg!(windows) {
            ("cmd.exe", &["/c", "set"])
        } else {
            ("env", &[])
        };
        launch.binary = program.to_owned();
        launch.env = ["PATH", "SystemRoot"]
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), std::env::var(name).ok()?)))
            .collect();
        // Cargo sets it for every test.
        for (clear_env, inherits) in [(false, true), (true, false)] {
            launch.clear_env = clear_env;
            let output = launch.program(arguments).output().await.unwrap();
            let shown = String::from_utf8_lossy(&output.stdout).into_owned();
            assert!(output.status.success(), "{output:?}");
            assert_eq!(shown.contains("CARGO_MANIFEST_DIR"), inherits, "{shown}");
        }
    }

    #[test]
    fn strict_config_drops_the_unload_delay_on_old_or_unknown_versions() {
        let mut launch = Launch::new(".");
        launch.env = vec![(LAUNCH_ARGS_ENV.to_owned(), "--strict-config".to_owned())];
        for (version, kept) in [
            (None, false),
            (Some("0.153.9"), false),
            (Some("0.154.0-alpha.1"), false),
            (Some("0.154.0"), true),
            (Some("1.0.0"), true),
        ] {
            launch.version = version.map(str::to_owned);
            assert_eq!(
                launch.arguments().contains(&"-c".to_owned()),
                kept,
                "version {version:?}"
            );
        }
    }
}
