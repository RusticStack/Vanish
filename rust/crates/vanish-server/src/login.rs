//! The environment of the user's login shell. What starts a server often lacks it: systemd and
//! desktops read no profile, and over SSH a `.bashrc` stops early because nobody sits there. The
//! agents' programs and the tokens that MCP servers name are then missing.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::Read as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};

/// `vanish login-shell PROGRAM ARGUMENTS` runs a program in a session of its own: an interactive
/// shell in the background of a terminal would be stopped by the system.
pub(crate) const COMMAND: &str = "login-shell";
/// Set once the environment was read, also for the shell that is asked, so a profile can look at it.
const DONE: &str = "VANISH_LOGIN_ENVIRONMENT";
/// Before and after the variables, because profiles print too.
const MARK: &[u8] = b"\0vanish\0";
/// For all shells together. A profile can be slow while the computer boots.
const PATIENCE: Duration = Duration::from_secs(20);
/// The part of it that is kept for the next shell.
const RESERVE: Duration = Duration::from_secs(5);
/// These belong to the shell itself.
const OWN: [&str; 6] = ["SHLVL", "PWD", "OLDPWD", "_", "TERM", DONE];
/// mise and fnm describe the `PATH` they made in these, so they come from the same shell.
const WITH_PATH: [&str; 2] = ["__MISE_DIFF", "FNM_MULTISHELL_PATH"];

type Variables = HashMap<OsString, OsString>;

/// Goes on as the same program and process when the login shell knows more than this process.
/// What is set here already stays, and `PATH` gets the folders of both.
pub(crate) fn take_environment() {
    if std::env::var_os(DONE).is_some() {
        return;
    }
    let here: Variables = std::env::vars_os().collect();
    let accounts = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let account = account_shell(&accounts, rustix::process::getuid().as_raw());
    let mut wanted = Variables::new();
    let missing = |name: &str| {
        here.get(OsStr::new(name))
            .is_none_or(|value| value.is_empty())
    };
    if missing("HOME")
        && let Some(home) = std::env::home_dir()
    {
        wanted.insert("HOME".into(), home.into());
    }
    if missing("SHELL")
        && let Some(shell) = &account
    {
        wanted.insert("SHELL".into(), shell.into());
    }
    let mut shells: Vec<OsString> = Vec::new();
    let known = [
        here.get(OsStr::new("SHELL")).cloned(),
        account.map(OsString::from),
    ];
    for shell in known.into_iter().flatten().chain(["/bin/bash".into()]) {
        if !shell.is_empty() && !shells.contains(&shell) {
            shells.push(shell);
        }
    }
    let deadline = Instant::now() + PATIENCE;
    let told = shells.iter().enumerate().find_map(|(index, shell)| {
        let kept = if index + 1 < shells.len() {
            RESERVE
        } else {
            Duration::ZERO
        };
        let limit = deadline
            .saturating_duration_since(Instant::now())
            .saturating_sub(kept);
        let told = ask(shell, &wanted, limit);
        if told.is_none() {
            eprintln!(
                "The login shell {} did not tell its environment.",
                shell.to_string_lossy()
            );
        }
        told
    });
    let told = told.unwrap_or_else(|| usual_folders(&here, &wanted));
    wanted.extend(news(&here, told));
    wanted.retain(|name, value| here.get(name) != Some(value));
    if wanted.is_empty() {
        return;
    }
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let mut arguments = std::env::args_os();
    let mut command = Command::new(program);
    // Whoever started this program looks for it by this name.
    if let Some(name) = arguments.next() {
        command.arg0(name);
    }
    let error = command.args(arguments).envs(wanted).env(DONE, "1").exec();
    eprintln!("Vanish could not take the login shell's environment: {error}");
}

/// The `PATH` of the login shell now, for programs installed since. Waits for the shell.
pub(crate) fn path() -> Option<OsString> {
    let accounts = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let shell = std::env::var_os("SHELL")
        .filter(|shell| !shell.is_empty())
        .or_else(|| {
            let user = rustix::process::getuid().as_raw();
            account_shell(&accounts, user).map(OsString::from)
        })
        .unwrap_or_else(|| "/bin/bash".into());
    ask(&shell, &Variables::new(), RESERVE)?.remove(OsStr::new("PATH"))
}

/// Becomes `arguments` in a new session.
pub(crate) fn run(arguments: &[OsString]) -> std::io::Error {
    let Some((program, arguments)) = arguments.split_first() else {
        return std::io::ErrorKind::InvalidInput.into();
    };
    if let Err(error) = rustix::process::setsid() {
        return error.into();
    }
    Command::new(program).args(arguments).exec()
}

/// The shell of a user, unless the account is closed for shells.
fn account_shell(accounts: &str, user: u32) -> Option<String> {
    let user = user.to_string();
    let fields: Vec<&str> = accounts
        .lines()
        .map(|line| line.split(':').collect::<Vec<_>>())
        .find(|fields| fields.get(2) == Some(&user.as_str()))?;
    let shell = *fields.get(6)?;
    let closed = shell.is_empty() || shell.ends_with("/nologin") || shell.ends_with("/false");
    (!closed).then(|| shell.to_owned())
}

/// All variables of a login shell, or nothing when it fails or takes too long.
fn ask(shell: &OsStr, wanted: &Variables, limit: Duration) -> Option<Variables> {
    let name = Path::new(shell).file_name()?.to_str()?;
    // Some profiles print a title before every command.
    let quiet = if matches!(name, "bash" | "zsh" | "ksh") {
        "trap - DEBUG; "
    } else {
        ""
    };
    let mut child = Command::new(std::env::current_exe().ok()?)
        .arg(COMMAND)
        .arg(shell)
        .arg("-ilc")
        .arg(format!(
            "{quiet}printf '\\0vanish\\0'; env -0; printf '\\0vanish\\0'"
        ))
        .envs(wanted)
        .env(DONE, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let text = text(&mut child, limit);
    // Also what the profile waits for. What it left running after an answer stays.
    let session = i32::try_from(child.id()).ok().and_then(Pid::from_raw);
    if let (None, Some(session)) = (&text, session) {
        let _ = kill_process_group(session, Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
    variables(&text?)
}

/// What the shell prints up to the second mark. Programs that a profile leaves running can hold
/// the output open, so its end is not waited for.
fn text(child: &mut Child, limit: Duration) -> Option<Vec<u8>> {
    let mut output = child.stdout.take()?;
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut text, mut part) = (Vec::new(), [0; 16 * 1024]);
        while let Ok(count @ 1..) = output.read(&mut part) {
            text.extend_from_slice(&part[..count]);
            if between(&text).is_some() {
                let _ = tell.send(text);
                return;
            }
        }
    });
    told.recv_timeout(limit).ok()
}

fn between(text: &[u8]) -> Option<&[u8]> {
    let find = |text: &[u8]| text.windows(MARK.len()).position(|part| part == MARK);
    let rest = &text[find(text)? + MARK.len()..];
    Some(&rest[..find(rest)?])
}

fn variables(text: &[u8]) -> Option<Variables> {
    let entries = between(text)?.split(|byte| *byte == 0);
    let found: Variables = entries
        .filter_map(|entry| {
            let equals = entry.iter().position(|byte| *byte == b'=')?;
            let name = std::str::from_utf8(&entry[..equals]).ok()?;
            let is_name = !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
            let value = OsStr::from_bytes(&entry[equals + 1..]);
            (is_name && !OWN.contains(&name)).then(|| (name.into(), value.to_owned()))
        })
        .collect();
    found.contains_key(OsStr::new("PATH")).then_some(found)
}

/// What a login shell adds to the variables of this process.
fn news(here: &Variables, told: Variables) -> Variables {
    let path = OsStr::new("PATH");
    told.into_iter()
        .filter_map(|(name, value)| {
            if name == path {
                let joined = here.get(path).and_then(|here| merged(&value, here));
                return Some((name, joined.unwrap_or(value)));
            }
            let follows = WITH_PATH.iter().any(|with| name == *with);
            (follows || !here.contains_key(&name)).then_some((name, value))
        })
        .collect()
}

fn merged(first: &OsStr, second: &OsStr) -> Option<OsString> {
    let mut folders: Vec<PathBuf> = Vec::new();
    for folder in std::env::split_paths(first).chain(std::env::split_paths(second)) {
        if !folder.as_os_str().is_empty() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    std::env::join_paths(folders).ok()
}

/// Where programs for one user mostly are, for when no shell answers.
fn usual_folders(here: &Variables, wanted: &Variables) -> Variables {
    let home = OsStr::new("HOME");
    let home = here
        .get(home)
        .filter(|home| !home.is_empty())
        .or_else(|| wanted.get(home));
    let folders = ["/home/linuxbrew/.linuxbrew/bin", "/usr/local/bin"].map(PathBuf::from);
    let folders = folders
        .into_iter()
        .chain(home.map(|home| Path::new(home).join(".local/bin")));
    let there: Vec<PathBuf> = folders.filter(|folder| folder.is_dir()).collect();
    let path = here.get(OsStr::new("PATH")).cloned().unwrap_or_default();
    std::env::join_paths(there)
        .ok()
        .and_then(|there| merged(&path, &there))
        .map(|path| Variables::from([("PATH".into(), path)]))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(variables: &[(&str, &str)]) -> Variables {
        variables
            .iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect()
    }

    #[test]
    fn a_profile_may_talk_before_and_after() {
        let text = b"Welcome\0vanish\0PATH=/a\0_=x\0B=two\nlines=2\0\0vanish\0Bye";
        assert_eq!(
            variables(text),
            Some(set(&[("PATH", "/a"), ("B", "two\nlines=2")]))
        );
        for cut in [
            "Welcome",
            "\0vanish\0PATH=/a\0B=t",
            "\0vanish\0B=1\0\0vanish\0",
        ] {
            assert_eq!(variables(cut.as_bytes()), None, "{cut:?}");
        }
    }

    #[test]
    fn what_is_set_stays_and_paths_are_joined() {
        let here = set(&[
            ("PATH", "/usr/bin:/mine"),
            ("LANG", "C"),
            ("__MISE_DIFF", "old"),
        ]);
        let told = [
            ("PATH", "/nvm:/usr/bin"),
            ("LANG", "de"),
            ("KEY", "1"),
            ("__MISE_DIFF", "new"),
        ];
        let news = news(&here, set(&told));
        let expected = [
            ("PATH", "/nvm:/usr/bin:/mine"),
            ("KEY", "1"),
            ("__MISE_DIFF", "new"),
        ];
        assert_eq!(news, set(&expected));
    }

    #[test]
    fn a_closed_account_has_no_shell() {
        let accounts = "root:x:0:0:root:/root:/bin/bash\nme:x:1000:1000:,,,:/home/me:/usr/bin/fish\nrun:x:99:99::/:/usr/sbin/nologin\n";
        assert_eq!(
            account_shell(accounts, 1000).as_deref(),
            Some("/usr/bin/fish")
        );
        assert_eq!(
            (account_shell(accounts, 99), account_shell(accounts, 5)),
            (None, None)
        );
    }
}
