//! Keeps every hook off. The checkout holds what another computer sent, and a repository can keep
//! its hooks in the working tree (a relative `core.hooksPath`), so none may run on it.

use std::ffi::OsStr;
use std::path::Path;

use super::error::MoveError;
use super::run::{Run, command};
use crate::git::{EnvChanges, GitCommand};

/// On the command line too: with a malformed inherited `GIT_CONFIG_COUNT`, nothing can be added
/// through the environment.
const ARGS: [&str; 4] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "submodule.recurse=false",
];

/// Git 2.55 and later switch an event off with these, also for hooks from conditional includes
/// that were not seen yet.
const EVENT_SWITCHES: [&str; 5] = [
    "hook.post-checkout.enabled",
    "hook.reference-transaction.enabled",
    "hook.post-merge.enabled",
    "hook.post-rewrite.enabled",
    "hook.post-index-change.enabled",
];

/// A git command that starts no hook from a hooks directory. Its environment comes from
/// [`HookSwitches::env`].
pub(super) fn hookless<I, S>(cwd: &Path, args: I) -> GitCommand
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    command(cwd, ARGS).args(args)
}

/// The config keys that switch configured hooks off.
#[derive(Debug, Clone)]
pub(super) struct HookSwitches(Vec<String>);

impl HookSwitches {
    /// The switches for every hook the configuration of `cwd` defines.
    pub(super) async fn read(run: Run<'_>, cwd: &Path) -> Result<Self, MoveError> {
        Self(EVENT_SWITCHES.map(str::to_owned).to_vec())
            .and(run, command(cwd, [] as [&str; 0]))
            .await
    }

    /// Adds the hooks configured where `command`, a git command without a subcommand, looks.
    pub(super) async fn and(
        mut self,
        run: Run<'_>,
        command: GitCommand,
    ) -> Result<Self, MoveError> {
        const UNREADABLE: &str = "Could not read Git hook configuration.";
        let listing = command
            .args([
                "config",
                "--null",
                "--get-regexp",
                r"^hook\..+\.(command|event|enabled)$",
            ])
            // With it set, `git config` reads only that file.
            .env_remove("GIT_CONFIG")
            .allow_failure()
            .fail_on_output_limit();
        let listed = run.run(listing).await?;
        // Exit 1 means no key matches.
        if listed.exit_code == 1 && listed.stdout.is_empty() {
            return Ok(self);
        }
        if listed.exit_code != 0 {
            return Err(MoveError::refused("config", UNREADABLE));
        }
        for record in listed
            .stdout
            .split('\0')
            .filter(|record| !record.is_empty())
        {
            let key = record.split('\n').next().unwrap_or(record);
            let name = key
                .strip_prefix("hook.")
                .and_then(|rest| rest.rsplit_once('.'))
                .map(|(name, _)| name)
                .filter(|name| !name.is_empty())
                .ok_or_else(|| MoveError::refused("config", UNREADABLE))?;
            let switch = format!("hook.{name}.enabled");
            if !self.0.contains(&switch) {
                self.0.push(switch);
            }
        }
        Ok(self)
    }

    /// `base` with the config that keeps hooks off, followed by `more` config.
    pub(super) fn env(
        &self,
        run: Run<'_>,
        mut base: EnvChanges,
        more: &[(&str, &str)],
    ) -> EnvChanges {
        let entries: Vec<(&str, &OsStr)> = [("core.hooksPath", "/dev/null")]
            .into_iter()
            .chain(self.0.iter().map(|switch| (switch.as_str(), "false")))
            .chain([("submodule.recurse", "false")])
            .chain(more.iter().copied())
            .map(|(key, value)| (key, OsStr::new(value)))
            .collect();
        let added = run.git.config_env(&base, &entries);
        base.extend(added);
        base
    }
}
