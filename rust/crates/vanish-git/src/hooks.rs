//! Which of a repository's hooks a command may start, and the approval of the hooks a push runs.
//!
//! An approved push runs exactly what was approved: the hooks are read again as the last step
//! before git starts, and it is given a hooks directory holding only launchers for those files.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::error::GitCommandError;
use crate::exec::{Call, CommitDriver, DriverError, pattern};
use crate::paths;

/// Git runs these around a push: `pre-push`, and `reference-transaction` as it records the pushed
/// ref. Server-side hooks run in the remote, and automatic maintenance is off.
const PUSH_HOOK_NAMES: [&str; 2] = ["pre-push", "reference-transaction"];

/// What husky 9 and Vite+ install as every hook: it sources `h` beside it, and that runner starts
/// the script of the hook's name one directory up.
const SHIM_FOR_SCRIPT_ABOVE: &str = "#!/usr/bin/env sh\n. \"$(dirname \"$0\")/h\"";

/// Which repository hooks git runs for a piece of work.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum HookPolicy {
    /// The repository's own.
    #[default]
    All,
    /// No hooks directory and no configured hook.
    None,
    /// Hooks run for the push alone, and only while they are what `digest` was taken from
    /// (`None`: none approved).
    ApprovedPush { digest: Option<String> },
}

/// A hook Git 2.54 and later runs from configuration (`hook.<name>.command`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookCommand {
    pub name: String,
    pub command: String,
}

/// What a push would run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushHooks {
    /// The files the digest covers: each hook file Git starts and, for the husky shim, the runner
    /// and script it names, but nothing those go on to run.
    pub files: Vec<String>,
    pub commands: Vec<HookCommand>,
    /// Changes when one of `files` is added, removed, moved or edited, or one of `commands`
    /// changes or is started at another point of the push.
    pub digest: String,
}

/// How one command's hooks are limited.
pub(crate) struct HookLimits {
    /// Replaces the repository's hooks directory.
    pub hooks_path: OsString,
    /// Configured hooks that may not start.
    pub off: Vec<String>,
    /// The approved launchers, removed once the command has ended.
    _directory: Option<tempfile::TempDir>,
}

struct ConfiguredHook {
    name: String,
    command: String,
    /// The points of a push that start it, read so that a doubt counts as one.
    push_events: Vec<&'static str>,
}

struct PushHookFile {
    name: &'static str,
    file: PathBuf,
}

struct ReadHooks {
    configured: Vec<ConfiguredHook>,
    run: Option<(Vec<PushHookFile>, PushHooks)>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    crate::text::hex(&Sha256::digest(bytes))
}

impl CommitDriver {
    /// The hooks a push from `cwd` would run now; `None` when it would run none.
    ///
    /// # Errors
    /// If git cannot say, or a hook file or the configuration cannot be read.
    pub async fn push_hooks(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<PushHooks>, DriverError> {
        Ok(self
            .read_push_hooks(cwd, cancel)
            .await?
            .run
            .map(|(_, hooks)| hooks))
    }

    /// Every hook Git's configuration defines, from all of its files and whatever they include.
    async fn configured_hooks(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Vec<ConfiguredHook>, DriverError> {
        // `git config` alone reads only the file `GIT_CONFIG` names; a push reads all of them.
        let call = Call::new(
            "GitVcsDriver.configuredHooks",
            cwd,
            [
                "config",
                "--null",
                "--get-regexp",
                r"^hook\..+\.(command|event|enabled)$",
            ],
        )
        .unset("GIT_CONFIG")
        .allow_failure();
        let listed = self.spawn(&call, None, None, cancel).await?;
        // Git exits 1 when no key matches.
        if listed.exit_code == 1 && listed.stdout.is_empty() {
            return Ok(Vec::new());
        }
        let unreadable = || GitCommandError {
            exit_code: Some(listed.exit_code),
            ..call.error("Could not read the hooks in Git's configuration.")
        };
        if listed.exit_code != 0 || listed.stdout_truncated {
            return Err(unreadable().into());
        }
        static KEY: LazyLock<Option<Regex>> =
            LazyLock::new(|| pattern(r"^hook\.(.+)\.(command|event|enabled)$"));
        struct Section<'a> {
            name: &'a str,
            command: &'a str,
            events: Vec<&'a str>,
            off: bool,
        }
        let mut sections: Vec<Section<'_>> = Vec::new();
        // One `key\nvalue` per record, or the key alone for a valueless one.
        for record in listed
            .stdout
            .split('\0')
            .filter(|record| !record.is_empty())
        {
            let (key, value) = match record.split_once('\n') {
                Some((key, value)) => (key, Some(value)),
                None => (record, None),
            };
            let Some((name, field)) = KEY
                .as_ref()
                .and_then(|regex| regex.captures(key))
                .and_then(|found| Some((found.get(1)?.as_str(), found.get(2)?.as_str())))
            else {
                return Err(unreadable().into());
            };
            let at = match sections.iter().position(|section| section.name == name) {
                Some(at) => at,
                None => {
                    sections.push(Section {
                        name,
                        command: "",
                        events: Vec::new(),
                        off: false,
                    });
                    sections.len() - 1
                }
            };
            let section = &mut sections[at];
            match field {
                "command" => section.command = value.unwrap_or(""),
                // Only the values Git surely reads as false turn a hook off here.
                "enabled" => {
                    let value = value.unwrap_or("true");
                    section.off = value.is_empty()
                        || ["false", "no", "off", "0"]
                            .iter()
                            .any(|off| value.eq_ignore_ascii_case(off));
                }
                // An empty value clears the events before it; one without a value is taken as
                // any event.
                _ if value == Some("") => section.events.clear(),
                _ => section.events.push(value.unwrap_or(PUSH_HOOK_NAMES[0])),
            }
        }
        Ok(sections
            .into_iter()
            // `hook.<event>.enabled` alone is Git 2.55's switch for an event, not a hook.
            .filter(|section| !section.command.is_empty() || !section.events.is_empty())
            .map(|section| ConfiguredHook {
                name: section.name.to_owned(),
                command: section.command.to_owned(),
                push_events: if section.off {
                    Vec::new()
                } else {
                    PUSH_HOOK_NAMES
                        .into_iter()
                        .filter(|event| section.events.contains(event))
                        .collect()
                },
            })
            .collect())
    }

    async fn read_push_hooks(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<ReadHooks, DriverError> {
        // Without --path-format, which Git before 2.31 echoes: absolute or relative to `cwd`.
        let call = Call::new(
            "GitVcsDriver.pushHooks",
            cwd,
            ["rev-parse", "--git-path", "hooks"],
        );
        let located = self.spawn(&call, None, None, cancel).await?;
        let answer = located.stdout.strip_suffix('\n').unwrap_or(&located.stdout);
        let answer = answer.strip_suffix('\r').unwrap_or(answer);
        if answer.is_empty() || located.stdout_truncated {
            return Err(call
                .error("Could not find the repository's hooks directory.")
                .into());
        }
        let hooks_dir = paths::resolve(cwd, answer);

        /// The file's contents; `None` when there is no such file, or Git would skip it.
        async fn read(file: &Path, runnable: bool) -> std::io::Result<Option<Vec<u8>>> {
            let info = match tokio::fs::metadata(file).await {
                Ok(info) => info,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    return Ok(None);
                }
                Err(error) => return Err(error),
            };
            if !info.is_file() || (runnable && !is_executable(&info)) {
                return Ok(None);
            }
            tokio::fs::read(file).await.map(Some)
        }
        let unreadable =
            |file: &Path| call.error(format!("Could not read the hook {}.", file.display()));

        let mut hooks = Vec::new();
        let mut covered: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        let mut cover = |file: PathBuf, contents: Vec<u8>| match covered
            .iter_mut()
            .find(|(existing, _)| *existing == file)
        {
            Some(existing) => existing.1 = contents,
            None => covered.push((file, contents)),
        };
        for name in PUSH_HOOK_NAMES {
            let file = paths::join(&hooks_dir, name);
            let Some(contents) = read(&file, true).await.map_err(|_| unreadable(&file))? else {
                continue;
            };
            let is_shim = String::from_utf8_lossy(&contents)
                .trim_start_matches('\u{feff}')
                .replace("\r\n", "\n")
                .trim()
                == SHIM_FOR_SCRIPT_ABOVE;
            hooks.push(PushHookFile {
                name,
                file: file.clone(),
            });
            cover(file, contents);
            if !is_shim {
                continue;
            }
            let above = hooks_dir.parent().unwrap_or(&hooks_dir);
            for named in [paths::join(&hooks_dir, "h"), paths::join(above, name)] {
                if let Some(more) = read(&named, false).await.map_err(|_| unreadable(&named))? {
                    cover(named, more);
                }
            }
        }
        let configured = self.configured_hooks(cwd, cancel).await?;
        let on_push = || {
            configured
                .iter()
                .filter(|hook| !hook.push_events.is_empty())
        };
        let commands: Vec<HookCommand> = on_push()
            .map(|hook| HookCommand {
                name: hook.name.clone(),
                command: hook.command.clone(),
            })
            .collect();
        if hooks.is_empty() && commands.is_empty() {
            return Ok(ReadHooks {
                configured,
                run: None,
            });
        }
        let mut parts: Vec<String> = covered
            .iter()
            .map(|(file, contents)| format!("{}\0{}", file.to_string_lossy(), sha256_hex(contents)))
            .collect();
        // With the points of the push that start it: the same command moved is a change.
        parts.extend(on_push().map(|hook| {
            format!(
                "hook\0{}\0{}\0{}",
                hook.name,
                hook.command,
                hook.push_events.join(",")
            )
        }));
        let approval = PushHooks {
            files: covered
                .iter()
                .map(|(file, _)| file.to_string_lossy().into_owned())
                .collect(),
            commands,
            digest: sha256_hex(parts.join("\n").as_bytes()),
        };
        Ok(ReadHooks {
            configured,
            run: Some((hooks, approval)),
        })
    }

    /// How this command's hooks are limited; `None` leaves the repository's. For an approved push
    /// this is the last step before git starts: anything but the approved hooks fails instead.
    pub(crate) async fn hook_limits(
        &self,
        call: &Call,
        cancel: &CancellationToken,
    ) -> Result<Option<HookLimits>, DriverError> {
        let none = |configured: Vec<ConfiguredHook>| {
            Some(HookLimits {
                hooks_path: "/dev/null".into(),
                off: configured.into_iter().map(|hook| hook.name).collect(),
                _directory: None,
            })
        };
        let digest = match &self.hooks {
            HookPolicy::All => return Ok(None),
            HookPolicy::ApprovedPush { digest } if call.pushes => digest,
            HookPolicy::None | HookPolicy::ApprovedPush { .. } => {
                return Ok(none(self.configured_hooks(&call.cwd, cancel).await?));
            }
        };
        let ReadHooks { configured, run } = self.read_push_hooks(&call.cwd, cancel).await?;
        let Some((hooks, approval)) = run else {
            return Ok(none(configured));
        };
        if digest.as_deref() != Some(approval.digest.as_str()) {
            return Err(DriverError::PushHooksUnapproved {
                error: Box::new(call.error(
                    "The repository's push hooks changed before the push started. Nothing was pushed.",
                )),
                hooks: Box::new(approval),
            });
        }
        let directory = self.approved_hooks_directory(call, &hooks, cancel).await?;
        Ok(Some(HookLimits {
            hooks_path: directory.path().as_os_str().to_owned(),
            off: configured
                .into_iter()
                .map(|hook| hook.name)
                .filter(|name| !approval.commands.iter().any(|hook| &hook.name == name))
                .collect(),
            _directory: Some(directory),
        }))
    }

    /// One launcher per approved hook, each starting it by its own path as husky's `$0` lookups
    /// need, in the server's state directory.
    async fn approved_hooks_directory(
        &self,
        call: &Call,
        hooks: &[PushHookFile],
        cancel: &CancellationToken,
    ) -> Result<tempfile::TempDir, DriverError> {
        let write = async {
            let parent = self.state_dir.join("push-hooks");
            tokio::fs::create_dir_all(&parent).await?;
            let directory = tempfile::Builder::new()
                .prefix("push-")
                .tempdir_in(&parent)?;
            for hook in hooks {
                let mut target = hook.file.to_string_lossy().into_owned();
                // Git for Windows starts hooks with its own sh, which reads forward slashes.
                if cfg!(windows) {
                    target = target.replace('\\', "/");
                }
                let script = format!(
                    "#!/bin/sh\nexec '{}' \"$@\"\n",
                    target.replace('\'', "'\\''")
                );
                write_script(&directory.path().join(hook.name), &script).await?;
            }
            std::io::Result::Ok(directory)
        };
        let directory = write.await.map_err(|_| {
            call.error("Could not prepare the approved push hooks. Nothing was pushed.")
        })?;
        check_scripts_start(call, directory.path(), cancel).await?;
        Ok(directory)
    }
}

async fn write_script(file: &Path, script: &str) -> std::io::Result<()> {
    tokio::fs::write(file, script).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).await?;
    }
    Ok(())
}

/// Git skips a hook it may not execute; Windows has no such bit, so any file counts.
#[cfg(unix)]
fn is_executable(info: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    info.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_: &std::fs::Metadata) -> bool {
    true
}

/// Git would skip a hook it may not execute, so this fails unless a script written the same way
/// ran. Windows has no such permission: Git's sh starts any file there.
#[cfg(not(unix))]
async fn check_scripts_start(_: &Call, _: &Path, _: &CancellationToken) -> Result<(), DriverError> {
    Ok(())
}

#[cfg(unix)]
async fn check_scripts_start(
    call: &Call,
    directory: &Path,
    cancel: &CancellationToken,
) -> Result<(), DriverError> {
    use std::process::Stdio;
    use std::time::Duration;

    const START_TIMEOUT: Duration = Duration::from_secs(10);
    // Not a hook's name, so Git would not start it, and gone again before the push.
    let probe = directory.join("started");
    let started = async {
        write_script(&probe, "#!/bin/sh\nexit 0\n").await?;
        let mut command = tokio::process::Command::new(&probe);
        command
            .current_dir(directory)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let status = command.status().await?;
        tokio::fs::remove_file(&probe).await?;
        std::io::Result::Ok(status.success())
    };
    let started = tokio::select! {
        () = cancel.cancelled() => return Err(DriverError::Cancelled),
        started = tokio::time::timeout(START_TIMEOUT, started) => started,
    };
    if matches!(started, Ok(Ok(true))) {
        return Ok(());
    }
    Err(call
        .error(
            "Could not start the repository's push hooks from the server's state directory. Nothing was pushed.",
        )
        .into())
}
