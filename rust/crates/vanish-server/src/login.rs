//! The environment of the user's login shell. A server that a desktop or systemd started lacks what
//! the user's profile sets: `PATH` with the agents' programs, tokens that MCP servers name.

use std::ffi::{OsStr, OsString};
use std::io::Read as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const DONE: &str = "VANISH_LOGIN_ENVIRONMENT";
/// Profiles may print something before it.
const MARK: &[u8] = b"\0vanish\0";
const PATIENCE: Duration = Duration::from_secs(8);

/// Goes on as the same program and process with the login shell's variables, when no shell started
/// it. Returns when there is nothing to do or the shell does not answer.
pub(crate) fn take_environment() {
    if std::env::var_os("SHLVL").is_some() || std::env::var_os(DONE).is_some() {
        return;
    }
    let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty());
    let shell = shell.unwrap_or_else(|| "/bin/bash".into());
    let Some(variables) = read(&shell) else {
        eprintln!(
            "The login shell {} did not tell its environment.",
            shell.to_string_lossy()
        );
        return;
    };
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let error = Command::new(program)
        .args(std::env::args_os().skip(1))
        .envs(variables)
        .env(DONE, "1")
        .exec();
    eprintln!("Vanish could not take the login shell's environment: {error}");
}

/// The `PATH` the login shell has now. Waits for the shell.
pub(crate) fn path() -> Option<OsString> {
    let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty());
    let variables = read(&shell.unwrap_or_else(|| "/bin/bash".into()))?;
    variables.into_iter().find(|(name, _)| name == "PATH").map(|(_, path)| path)
}

fn read(shell: &OsStr) -> Option<Vec<(OsString, OsString)>> {
    let mut child = Command::new(shell)
        .args(["-ilc", "printf '\\0vanish\\0'; exec env -0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    let mut output = child.stdout.take()?;
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = output.read_to_end(&mut text);
        let _ = tell.send(text);
    });
    let text = told.recv_timeout(PATIENCE);
    let _ = child.kill();
    let _ = child.wait();
    variables(&text.ok()?)
}

fn variables(text: &[u8]) -> Option<Vec<(OsString, OsString)>> {
    let start = text.windows(MARK.len()).position(|part| part == MARK)? + MARK.len();
    let found: Vec<_> = text[start..]
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let equals = entry.iter().position(|byte| *byte == b'=')?;
            let (name, value) = (&entry[..equals], &entry[equals + 1..]);
            // These are the shell's own.
            let own: [&[u8]; 4] = [b"SHLVL", b"PWD", b"OLDPWD", b"_"];
            (!name.is_empty() && !own.contains(&name)).then(|| {
                (
                    OsStr::from_bytes(name).to_owned(),
                    OsStr::from_bytes(value).to_owned(),
                )
            })
        })
        .collect();
    (!found.is_empty()).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::{read, variables};

    #[test]
    fn a_profile_may_talk() {
        let found = variables(b"Welcome\0vanish\0A=1\0_=x\0B=two\nlines=2\0").unwrap();
        let found: Vec<_> = found
            .iter()
            .map(|(name, value)| (name.to_str().unwrap(), value.to_str().unwrap()))
            .collect();
        assert_eq!(found, [("A", "1"), ("B", "two\nlines=2")]);
        assert!(variables(b"nothing").is_none());
    }

    #[test]
    fn a_shell_tells_its_environment() {
        let found = read("/bin/bash".as_ref()).unwrap();
        assert!(found.iter().any(|(name, _)| name == "PATH"));
    }
}
