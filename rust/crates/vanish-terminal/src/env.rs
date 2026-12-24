//! What a new terminal shell is started with: the shells to try and their environment.

use std::path::Path;

use crate::types::Env;

/// The tmux/screen/Zellij keys name the multiplexer pane that launched the server, so inheriting
/// them points multiplexer-aware tools at that unrelated pane.
const BLOCKLIST: [&str; 10] = [
    "PORT",
    "ELECTRON_RENDERER_PORT",
    "ELECTRON_RUN_AS_NODE",
    "TMUX",
    "TMUX_PANE",
    "STY",
    "WINDOW",
    "ZELLIJ",
    "ZELLIJ_SESSION_NAME",
    "ZELLIJ_PANE_ID",
];
/// Tells port discovery which thread a process belongs to.
pub const THREAD_ENV: &str = "VANISH_THREAD_ID";
/// PowerShell decodes native output with the console code page (often OEM 437), mangling UTF-8.
const POWERSHELL_UTF8_SETUP: &str =
    "[Console]::OutputEncoding = $OutputEncoding = [System.Text.UTF8Encoding]::new()";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shell {
    pub program: String,
    pub args: Vec<String>,
}

impl Shell {
    pub fn label(&self) -> String {
        if self.args.is_empty() {
            return self.program.clone();
        }
        format!("{} {}", self.program, self.args.join(" "))
    }

    /// The shell with the arguments that make it behave as a terminal shell.
    pub fn from_command(program: &str) -> Self {
        let name = program
            .rsplit(if cfg!(windows) {
                &['/', '\\'][..]
            } else {
                &['/'][..]
            })
            .find(|part| !part.is_empty())
            .unwrap_or(program)
            .to_lowercase();
        let args: &[&str] = match name.as_str() {
            "pwsh.exe" | "powershell.exe" if cfg!(windows) => {
                &["-NoLogo", "-NoExit", "-Command", POWERSHELL_UTF8_SETUP]
            }
            "bash.exe" | "bash" if cfg!(windows) => &["--login", "-i"],
            "zsh" if !cfg!(windows) => &["-o", "nopromptsp"],
            _ => &[],
        };
        Self {
            program: program.to_owned(),
            args: args.iter().map(|&a| a.to_owned()).collect(),
        }
    }
}

/// Reads a command line such as `$SHELL` may hold and returns the program.
fn program_of(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if cfg!(windows) {
        return Some(trimmed.to_owned());
    }
    if let Some(quote) = trimmed.chars().next().filter(|c| matches!(c, '\'' | '"'))
        && let Some(end) = trimmed[1..].find(quote)
    {
        let after = &trimmed[end + 2..];
        if after.is_empty() || after.starts_with(char::is_whitespace) {
            return Some(trimmed[1..=end].to_owned()).filter(|p| !p.is_empty());
        }
    }
    if trimmed.starts_with('/') && trimmed.contains(char::is_whitespace) {
        // Unquoted paths are ambiguous; prefer the longest existing file over flag syntax.
        let mut candidate = trimmed;
        loop {
            if Path::new(candidate).is_file() {
                return Some(candidate.to_owned());
            }
            let Some(at) = candidate.rfind(char::is_whitespace) else {
                break;
            };
            candidate = candidate[..at].trim_end();
        }
    }
    let end = trimmed
        .match_indices(char::is_whitespace)
        .find(|(at, _)| trimmed[*at..].trim_start().starts_with('-'))
        .map_or(trimmed.len(), |(at, _)| at);
    let program = trimmed[..end].trim_start_matches(['\'', '"']);
    let program = program.trim_end_matches(['\'', '"']);
    (!program.is_empty()).then(|| program.to_owned())
}

/// Looks a variable up, ignoring case on Windows.
pub(crate) fn key_of<'a>(env: &'a Env, name: &str) -> Option<&'a String> {
    if cfg!(windows) {
        env.keys().find(|k| k.eq_ignore_ascii_case(name))
    } else {
        env.get_key_value(name).map(|(k, _)| k)
    }
}

pub(crate) fn get<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
    key_of(env, name)
        .and_then(|k| env.get(k))
        .map(String::as_str)
}

/// The shells to try, in order: the configured one first, then the platform's usual ones.
pub fn shell_candidates(configured: Option<&str>, resolved: Option<&str>, env: &Env) -> Vec<Shell> {
    // The configured value is an executable path, not a command line; spaces belong to it.
    let mut programs: Vec<Option<String>> = vec![
        configured
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_owned),
    ];
    let default = if cfg!(windows) {
        "pwsh.exe".to_owned()
    } else {
        get(env, "SHELL").unwrap_or("bash").to_owned()
    };
    programs.push(program_of(resolved.unwrap_or(&default)));
    if cfg!(windows) {
        let root = [get(env, "SystemRoot"), get(env, "windir")]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|v| !v.is_empty())
            .unwrap_or("C:\\Windows")
            .trim_end_matches(['\\', '/']);
        programs.extend([
            Some("pwsh.exe".to_owned()),
            Some(format!(
                "{root}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"
            )),
            Some("powershell.exe".to_owned()),
            get(env, "ComSpec")
                .filter(|c| !c.is_empty())
                .map(str::to_owned),
            Some(format!("{root}\\System32\\cmd.exe")),
            Some("cmd.exe".to_owned()),
        ]);
    } else {
        programs.push(get(env, "SHELL").and_then(program_of));
        programs.extend(
            ["/bin/zsh", "/bin/bash", "/bin/sh", "zsh", "bash", "sh"].map(|s| Some(s.to_owned())),
        );
    }
    let mut shells: Vec<Shell> = Vec::new();
    for program in programs.into_iter().flatten() {
        let shell = Shell::from_command(&program);
        if !shells.iter().any(|s| s.label() == shell.label()) {
            shells.push(shell);
        }
    }
    shells
}

pub struct SpawnEnv<'a> {
    pub base: &'a Env,
    pub runtime: Option<&'a Env>,
    /// Inherited variables the shell must not see.
    pub unset: &'a [String],
    pub home: &'a str,
    pub thread_id: &'a str,
    pub cwd: &'a str,
    pub version: &'a str,
    pub browser_command: Option<&'a str>,
}

fn expand_home(name: &str, value: &str, home: &str) -> String {
    if !matches!(name, "CODEX_HOME" | "CLAUDE_CONFIG_DIR") {
        return value.to_owned();
    }
    if value == "~" {
        return home.to_owned();
    }
    match value
        .strip_prefix("~/")
        .or_else(|| value.strip_prefix("~\\"))
    {
        Some(rest) => Path::new(home).join(rest).to_string_lossy().into_owned(),
        None => value.to_owned(),
    }
}

fn set(env: &mut Env, name: &str, value: String) {
    let key = key_of(env, name)
        .cloned()
        .unwrap_or_else(|| name.to_owned());
    env.insert(key, value);
}

pub fn spawn_env(input: &SpawnEnv<'_>) -> Env {
    let fold = |name: &str| {
        if cfg!(windows) {
            name.to_uppercase()
        } else {
            name.to_owned()
        }
    };
    let unset: Vec<String> = input.unset.iter().map(|n| fold(n)).collect();
    let mut env: Env = input
        .base
        .iter()
        .filter(|(key, _)| {
            let upper = key.to_uppercase();
            !(upper.starts_with("VANISH_")
                || upper.starts_with("VITE_")
                || BLOCKLIST.contains(&upper.as_str())
                || unset.contains(&fold(key))
                || cfg!(windows) && (upper == "TERM_PROGRAM" || upper == "TERM_PROGRAM_VERSION"))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    // Tools inside the integrated terminal see this app, not what launched the server.
    env.insert("TERM_PROGRAM".into(), "vanish".into());
    env.insert("TERM_PROGRAM_VERSION".into(), input.version.into());
    for (key, value) in input.runtime.into_iter().flatten() {
        let name = fold(key);
        set(&mut env, key, expand_home(&name, value, input.home));
    }
    set(&mut env, THREAD_ENV, input.thread_id.to_owned());
    // A BROWSER the user or provider set, even an empty one, wins, and so does removing it.
    if let Some(browser) = input.browser_command
        && !unset.iter().any(|n| n == "BROWSER")
        && key_of(&env, "BROWSER").is_none()
    {
        env.insert("BROWSER".into(), browser.into());
    }
    if get(&env, "COLORTERM").is_none_or(str::is_empty)
        && input.runtime.is_none_or(|r| !r.contains_key("COLORTERM"))
    {
        set(&mut env, "COLORTERM", "truecolor".into());
    }
    // fish 4.1+ can wait 10s at startup for a DA1 reply before a renderer can answer.
    let fish = get(&env, "fish_features").unwrap_or("").to_owned();
    if !fish.contains("query-term") {
        let value = if fish.is_empty() {
            "no-query-term".to_owned()
        } else {
            format!("{fish},no-query-term")
        };
        set(&mut env, "fish_features", value);
    }
    if cfg!(windows) {
        // ConPTY does not set TERM itself; without it tools see a missing or 16-color terminal.
        if key_of(&env, "TERM").is_none() {
            env.insert("TERM".into(), "xterm-256color".into());
        }
    } else {
        env.insert("TERM".into(), "xterm-256color".into());
        env.insert("PWD".into(), input.cwd.into());
        strip_appimage(&mut env);
    }
    env
}

/// AppImage mount paths would make child commands resolve against the mount, not the system.
fn strip_appimage(env: &mut Env) {
    if !env.contains_key("APPIMAGE") && !env.contains_key("APPDIR") {
        return;
    }
    fn parts(path: &str) -> (bool, Vec<&str>) {
        let parts = path
            .split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .collect();
        (path.starts_with('/'), parts)
    }
    let app_dir = env.get("APPDIR").cloned().unwrap_or_default();
    for key in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
        env.remove(key);
    }
    let app_dir = parts(&app_dir);
    if app_dir.1.is_empty() {
        return;
    }
    for key in [
        "PATH",
        "LD_LIBRARY_PATH",
        "XDG_DATA_DIRS",
        "GSETTINGS_SCHEMA_DIR",
    ] {
        let Some(value) = env.get(key) else {
            continue;
        };
        let separators: &[char] = if key == "LD_LIBRARY_PATH" {
            &[':', ';']
        } else {
            &[':']
        };
        let segments: Vec<&str> = value.split(separators).collect();
        let kept: Vec<&str> = segments
            .iter()
            .copied()
            .filter(|segment| {
                let (absolute, p) = parts(segment);
                // Where ".." lands depends on symlinks, so keep such an entry.
                !(absolute == app_dir.0 && p.starts_with(&app_dir.1) && !p.contains(&".."))
            })
            .collect();
        if kept.len() == segments.len() {
            continue;
        }
        match kept.as_slice() {
            [] => {
                env.remove(key);
            }
            // A lone empty entry means the current directory; "" would mean none.
            [""] => {
                env.insert(key.into(), ":".into());
            }
            _ => {
                let joined = kept.join(":");
                env.insert(key.into(), joined);
            }
        }
    }
}
