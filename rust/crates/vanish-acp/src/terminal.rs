//! ACP client terminals for Devin. The process belongs to a single chat turn.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::{oneshot, watch};
use vanish_terminal::env::{SpawnEnv, spawn_env};
use vanish_terminal::process::{OwnedChild, find_program};
use vanish_terminal::types::Env;

use crate::Launch;

const OUTPUT_LIMIT: usize = 1024 * 1024;

#[derive(Deserialize)]
struct Variable {
    name: String,
    value: String,
}

/// Kept only in memory until the user decides. An environment may contain secrets.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalCommand {
    command: String,
    args: Option<Vec<String>>,
    cwd: Option<PathBuf>,
    env: Option<Vec<Variable>>,
    output_byte_limit: Option<u64>,
}

fn reserved(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name.starts_with("VANISH_") || name.starts_with("T3_ACP_MCP_") || name == "T3CODE_THREAD_ID"
}

impl TerminalCommand {
    pub fn parse(params: Value, cwd: &Path) -> Result<Self, &'static str> {
        let mut request: Self =
            serde_json::from_value(params).map_err(|_| "Invalid terminal request")?;
        if request.command.trim().is_empty()
            || request.command.contains('\0')
            || request.args.iter().flatten().any(|arg| arg.contains('\0'))
            || !request
                .cwd
                .get_or_insert_with(|| cwd.to_owned())
                .is_absolute()
            || request.env.iter().flatten().any(|var| {
                var.name.is_empty()
                    || var.name.contains(['=', '\0', '\n', '\r'])
                    || reserved(&var.name)
                    || var.value.contains('\0')
            })
        {
            return Err("Invalid terminal command, directory or environment");
        }
        Ok(request)
    }

    #[must_use]
    pub fn prompt(&self) -> String {
        let mut text = self.command.clone();
        for arg in self.args.iter().flatten() {
            text.push_str(&format!(" {arg:?}"));
        }
        if let Some(cwd) = &self.cwd {
            text.push_str(&format!("\nIn {}", cwd.display()));
        }
        if let Some(vars) = &self.env
            && !vars.is_empty()
        {
            text.push_str("\nEnvironment variables: ");
            text.push_str(
                &vars
                    .iter()
                    .map(|var| var.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        text
    }

    /// The caller checks the session, turn and approval before calling this.
    pub fn start(
        self,
        launch: &Launch,
        thread: &str,
        runtime: &Env,
    ) -> Result<Terminal, &'static str> {
        let cwd = self.cwd.ok_or("Missing terminal directory")?;
        let base: Env = launch
            .env
            .iter()
            .filter_map(|(name, value)| {
                let name = name.to_str()?;
                (!reserved(name)).then_some((name.to_owned(), value.to_str()?.to_owned()))
            })
            .collect();
        let mut vars = runtime.clone();
        vars.retain(|name, _| !reserved(name));
        for variable in self.env.into_iter().flatten() {
            if cfg!(windows) {
                vars.retain(|k, _| !k.eq_ignore_ascii_case(&variable.name));
            }
            vars.insert(variable.name, variable.value);
        }
        let env = spawn_env(&SpawnEnv {
            base: &base,
            runtime: Some(&vars),
            thread_id: thread,
            cwd: &cwd.to_string_lossy(),
            version: env!("CARGO_PKG_VERSION"),
            browser_command: None,
        });
        let args = self.args.unwrap_or_default();
        let mut command = if args.is_empty() {
            // With no args Devin sends shell source, including on Windows.
            shell(&base, self.command)?
        } else {
            let program = find_program(&self.command, &env, &cwd)
                .filter(|path| {
                    !cfg!(windows)
                        || path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                })
                .ok_or("Terminal program not found")?;
            let mut command = Command::new(program);
            command.args(args);
            command
        };
        command
            .current_dir(cwd)
            .env_clear()
            .envs(env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let limit = self
            .output_byte_limit
            .unwrap_or(OUTPUT_LIMIT as u64)
            .min(OUTPUT_LIMIT as u64);
        Terminal::start(&mut command, limit as usize)
    }
}

#[cfg(windows)]
fn shell(base: &Env, source: String) -> Result<Command, &'static str> {
    // Resolve from the host, never from the project or a request's PATH.
    let bash = base
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))
        .into_iter()
        .flat_map(|(_, path)| std::env::split_paths(path))
        .filter(|dir| dir.is_absolute() && dir.join("git.exe").is_file())
        .filter_map(|dir| {
            let root = dir.parent()?;
            let bash = root.join("bin/bash.exe");
            bash.is_file().then_some(bash)
        })
        .next()
        .ok_or("Devin needs Git Bash on Windows. Install Git for Windows and add Git to PATH.")?;
    let mut command = Command::new(bash);
    command.args(["--noprofile", "--norc", "-c", &source]);
    Ok(command)
}

#[cfg(not(windows))]
fn shell(_base: &Env, source: String) -> Result<Command, &'static str> {
    let mut command = Command::new(if Path::new("/bin/bash").is_file() {
        "/bin/bash"
    } else {
        "/bin/sh"
    });
    command.args(["-c", &source]);
    Ok(command)
}

struct Tail {
    limit: usize,
    bytes: VecDeque<u8>,
    truncated: bool,
}

impl Tail {
    fn append(&mut self, data: &[u8]) {
        let discard = (self.bytes.len() + data.len()).saturating_sub(self.limit);
        self.truncated |= discard > 0;
        self.bytes.drain(..discard.min(self.bytes.len()));
        self.bytes
            .extend(&data[data.len().saturating_sub(self.limit)..]);
    }

    fn text(&mut self) -> String {
        let bytes = self.bytes.make_contiguous();
        // A byte limit can land halfway through a UTF-8 character.
        let start = if self.truncated {
            bytes.iter().take_while(|b| **b & 0xc0 == 0x80).count()
        } else {
            0
        };
        String::from_utf8_lossy(&bytes[start..]).into_owned()
    }
}

async fn drain(mut reader: impl AsyncRead + Unpin, tail: &Mutex<Tail>) {
    let mut buffer = [0; 8192];
    while let Ok(n @ 1..) = reader.read(&mut buffer).await {
        tail.lock()
            .unwrap_or_else(|e| e.into_inner())
            .append(&buffer[..n]);
    }
}

/// Dropping the handle closes the stop channel and ends the entire process tree.
pub struct Terminal {
    tail: Arc<Mutex<Tail>>,
    exit: watch::Receiver<Option<Value>>,
    stop: Option<oneshot::Sender<()>>,
}

impl Terminal {
    fn start(command: &mut Command, limit: usize) -> Result<Self, &'static str> {
        let mut child =
            OwnedChild::spawn(command).map_err(|_| "Could not start the terminal command")?;
        let stdout = child.child.stdout.take().ok_or("Missing terminal output")?;
        let stderr = child.child.stderr.take().ok_or("Missing terminal errors")?;
        let tail = Arc::new(Mutex::new(Tail {
            limit,
            bytes: VecDeque::new(),
            truncated: false,
        }));
        let output = Arc::clone(&tail);
        let (stop, stopped) = oneshot::channel();
        let (done, exit) = watch::channel(None);
        tokio::spawn(async move {
            let wait = async move {
                let status = tokio::select! {
                    result = child.child.wait() => result.ok(),
                    _ = stopped => { child.kill().await; child.child.try_wait().ok().flatten() },
                };
                // Close any descendants still holding one of the pipes open.
                drop(child);
                let code = status.as_ref().and_then(std::process::ExitStatus::code);
                json!({"exitCode": code, "signal": null})
            };
            let (status, (), ()) =
                tokio::join!(wait, drain(stdout, &output), drain(stderr, &output));
            let _ = done.send(Some(status));
        });
        Ok(Self {
            tail,
            exit,
            stop: Some(stop),
        })
    }

    #[must_use]
    pub fn output(&self) -> Value {
        let status = self.exit.borrow().clone();
        let mut tail = self.tail.lock().unwrap_or_else(|e| e.into_inner());
        let mut result = json!({"output": tail.text(), "truncated": tail.truncated});
        if let Some(status) = status {
            result["exitStatus"] = status;
        }
        result
    }

    pub fn kill(&mut self) {
        self.stop.take();
    }

    pub fn wait(&self) -> impl Future<Output = Value> + Send + 'static {
        let mut exit = self.exit.clone();
        async move {
            if exit.borrow().is_none() {
                let _ = exit.changed().await;
            }
            exit.borrow()
                .clone()
                .unwrap_or_else(|| json!({"exitCode": null, "signal": null}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn launch() -> Launch {
        let mut launch = Launch::default();
        for key in ["PATH", "SystemRoot", "WINDIR", "TEMP", "TMP"] {
            if let Some(value) = std::env::var_os(key) {
                launch.env.insert(key.into(), value);
            }
        }
        launch
            .env
            .insert("VANISH_THREAD_ID".into(), "unrelated".into());
        launch
            .env
            .insert("T3_ACP_MCP_OTHER".into(), "unrelated".into());
        launch
    }

    #[tokio::test]
    async fn devin_shell_uses_the_thread_environment_and_keeps_a_utf8_tail_after_exit() {
        let cwd = tempfile::Builder::new()
            .prefix("shell with spaces ")
            .tempdir()
            .unwrap();
        let request = TerminalCommand::parse(json!({
            "command":r#"printf '%s' "$VANISH_THREAD_ID$T3_ACP_MCP_OTHER/$TEST/"; printf '\303\251end'; exit 3"#,
            "env":[{"name":"TEST","value":"override"}],
        }), cwd.path()).unwrap();
        let runtime = Env::from([("TEST".into(), "original".into())]);
        let terminal = request.start(&launch(), "ours", &runtime).unwrap();
        let status = tokio::time::timeout(Duration::from_secs(10), terminal.wait())
            .await
            .unwrap();
        assert_eq!(status["exitCode"], 3);
        assert_eq!(
            terminal.output(),
            json!({"output":"ours/override/éend","exitStatus":status,"truncated":false})
        );
        assert_eq!(terminal.wait().await, status);
        for (limit, expected) in [(0, ""), (4, "end"), (5, "éend"), (7, "abéend")] {
            let mut tail = Tail {
                limit,
                bytes: VecDeque::new(),
                truncated: false,
            };
            tail.append(b"ab\xc3");
            tail.append(b"\xa9end");
            assert_eq!(tail.text(), expected);
            assert_eq!(tail.truncated, limit < 7);
        }
    }

    #[tokio::test]
    async fn devin_commands_with_arguments_run_as_an_executable() {
        let cwd = tempfile::tempdir().unwrap();
        let request =
            TerminalCommand::parse(json!({"command":"git","args":["--version"]}), cwd.path())
                .unwrap();
        assert!(request.prompt().contains("--version"));
        let terminal = request.start(&launch(), "ours", &Env::new()).unwrap();
        let status = tokio::time::timeout(Duration::from_secs(10), terminal.wait())
            .await
            .unwrap();
        assert_eq!(status["exitCode"], 0);
        assert!(
            terminal.output()["output"]
                .as_str()
                .unwrap()
                .starts_with("git version ")
        );
    }

    #[tokio::test]
    async fn devin_kill_and_release_end_the_command_even_with_open_pipes() {
        let cwd = tempfile::tempdir().unwrap();
        for release in [true, false] {
            // The test owns the writer. The shell blocks with no timer and no busy loop.
            let (read, _write) = std::io::pipe().unwrap();
            let launch = launch();
            let base = launch
                .env
                .iter()
                .map(|(k, v)| {
                    (
                        k.to_string_lossy().into_owned(),
                        v.to_string_lossy().into_owned(),
                    )
                })
                .collect();
            let mut command = shell(&base, "read -r line".into()).unwrap();
            command
                .current_dir(cwd.path())
                .env_clear()
                .envs(base)
                .stdin(Stdio::from(read))
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            let mut terminal = Terminal::start(&mut command, 32).unwrap();
            let ended = terminal.wait();
            if release {
                drop(terminal);
            } else {
                terminal.kill();
            }
            let status = tokio::time::timeout(Duration::from_secs(10), ended)
                .await
                .unwrap();
            assert_ne!(status["exitCode"], 0);
        }
    }

    #[test]
    fn devin_requires_an_absolute_workspace_and_cannot_reassign_a_terminal() {
        let dir = tempfile::tempdir().unwrap();
        for params in [
            json!({"command":"printf","cwd":"other"}),
            json!({"command":"printf","env":[{"name":"Vanish_Thread_Id","value":"other"}]}),
            json!({"command":"printf","args":"not an argument list"}),
        ] {
            assert!(TerminalCommand::parse(params, dir.path()).is_err());
        }
    }
}
