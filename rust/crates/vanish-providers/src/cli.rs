//! Devin and Grok Build each own their profile. Model discovery opens a blank
//! ACP session in an empty folder, without any MCP servers or prompts.

use std::path::{Path, PathBuf};
use std::time::Duration;

use vanish_acp::{Agent, Cli, Error, Launch, SessionInfo, SessionOptions};
use vanish_contracts::{
    RuntimeMode, ServerProvider, ServerProviderAuthStatus as Auth, ServerProviderModel,
    ServerProviderSetup, ServerProviderSkill, ServerProviderState as State,
    ServerProviderWorkspaceSnapshot,
};

use crate::acp_options;
use crate::env::{self, Env};
use crate::instances::CliSettings;
use crate::models::plain_model;
use crate::process;
use crate::snapshot;
use crate::version;

/// Devin can open a session even when signed out. Don't interpret a failed
/// status check as a successful account check.
fn devin_signed_out(status: Result<process::Output, process::RunError>) -> Result<bool, String> {
    let failed =
        || "Devin could not check its account. Run devin auth status and refresh Devin.".to_owned();
    let status = status.map_err(|_| failed())?;
    for text in [&status.stdout, &status.stderr] {
        let lower = text.to_ascii_lowercase();
        if lower.contains("not logged in") || lower.contains("not signed in") {
            return Ok(true);
        }
    }
    if status.code != Some(0)
        || (status.stdout.trim().is_empty() && status.stderr.trim().is_empty())
    {
        return Err(failed());
    }
    Ok(false)
}

#[derive(Debug)]
pub(crate) struct CliAccount {
    pub cli: Cli,
    pub env: Env,
    pub binary: String,
    folder: PathBuf,
}

impl CliAccount {
    pub fn new(cli: Cli, settings: &CliSettings, base: &Env, folder: &Path) -> Self {
        let mut env = base.clone();
        env::add_vendor_folders(&mut env);
        env::never_ask(&mut env);
        let binary = match settings.binary_path.trim() {
            "" => cli.driver().to_owned(),
            path => env::expand_home(path, &env::home(base))
                .to_string_lossy()
                .into_owned(),
        };
        Self {
            cli,
            env,
            binary,
            folder: folder.to_owned(),
        }
    }

    pub fn launch(&self) -> Result<Launch, String> {
        let program = process::locate(&self.binary, &self.env).ok_or_else(|| {
            format!(
                "Install {} on this computer or select the path to {}.",
                self.cli.name(),
                self.cli.driver()
            )
        })?;
        #[cfg(windows)]
        if !program
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err(format!(
                "Select the {} executable, ending in .exe.",
                self.cli.name()
            ));
        }
        Ok(Launch {
            program,
            args: self.cli.arguments().iter().map(Into::into).collect(),
            env: self
                .env
                .iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
            ..Launch::default()
        })
    }

    pub fn pending(&self, mut provider: ServerProvider, enabled: bool) -> ServerProvider {
        provider.enabled = enabled;
        provider.setup = Some(ServerProviderSetup {
            can_install: self.binary == self.cli.driver(),
            can_authenticate: false,
        });
        provider.supports_text_generation = Some(false);
        provider.supports_conversation_rollback = Some(false);
        provider.show_interaction_mode_toggle = Some(false);
        provider.supported_runtime_modes = Some(vec![RuntimeMode::ApprovalRequired]);
        if !enabled {
            provider.workspace_snapshots = Some(Vec::new());
            provider.status = State::Disabled;
        }
        provider
    }

    pub fn signed_out(&self, provider: &mut ServerProvider) {
        provider.status = State::Warning;
        provider.auth = snapshot::auth(Auth::Unauthenticated);
        provider.message = Some(self.cli.sign_in().to_owned());
        provider.models.clear();
        provider.slash_commands.clear();
        provider.skills.clear();
        provider.workspace_snapshots = Some(Vec::new());
    }

    pub async fn check(&self, provider: ServerProvider) -> ServerProvider {
        let mut provider = self.pending(provider, true);
        if let Err(message) = self.probe(&mut provider).await {
            provider.status = State::Error;
            provider.message = Some(message);
        }
        provider
    }

    async fn probe(&self, provider: &mut ServerProvider) -> Result<(), String> {
        let launch = self.launch()?;
        provider.installed = true;
        let env = env::for_probe(&self.env);
        let command = |args: &[&str]| process::command(&launch.program, args, &env, &self.folder);
        let limit = Duration::from_secs(20);
        let failed = || format!("{} could not report its version.", self.cli.name());
        let version = process::run(command(&["--version"]), limit)
            .await
            .map_err(|_| failed())?;
        if version.code != Some(0) {
            return Err(failed());
        }
        provider.version =
            version::first_in(&version.stdout).or_else(|| version::first_in(&version.stderr));
        if self.cli == Cli::Devin {
            let status = process::run(
                command(&["auth", "status", "--process-model", "in-process"]),
                limit,
            )
            .await;
            if devin_signed_out(status)? {
                self.signed_out(provider);
                return Ok(());
            }
        }
        let folder = tempfile::Builder::new()
            .prefix("vanish-acp-")
            .tempdir()
            .map_err(|_| "Could not create an empty folder for model discovery.".to_owned())?;
        let mut options = SessionOptions::new(launch, folder.path());
        options.cli = Some(self.cli);
        match Agent::start(&options).await {
            Ok((agent, info)) => {
                self.learn(provider, &info, None);
                agent.stop().await;
            }
            Err(Error::AuthRequired(_)) => self.signed_out(provider),
            Err(_) => {
                return Err(format!(
                    "{} could not open an ACP session. {}",
                    self.cli.name(),
                    self.cli.sign_in()
                ));
            }
        }
        Ok(())
    }

    /// The account's default comes from a blank session. A chat's picks must not
    /// turn into defaults for other chats.
    pub fn learn(&self, provider: &mut ServerProvider, info: &SessionInfo, cwd: Option<&Path>) {
        provider.installed = true;
        if self.cli == Cli::Devin {
            let modes = info.mode_ids();
            provider.supported_runtime_modes = Some(
                [
                    RuntimeMode::ApprovalRequired,
                    RuntimeMode::AutoAcceptEdits,
                    RuntimeMode::Auto,
                    RuntimeMode::FullAccess,
                ]
                .into_iter()
                .filter(|mode| match mode {
                    RuntimeMode::ApprovalRequired => modes.contains(&"ask"),
                    RuntimeMode::AutoAcceptEdits => modes.contains(&"accept-edits"),
                    RuntimeMode::Auto => modes.contains(&"smart"),
                    RuntimeMode::FullAccess => modes.contains(&"bypass"),
                })
                .collect(),
            );
            provider.show_interaction_mode_toggle = Some(modes.contains(&"plan"));
            if !modes.contains(&"ask") {
                provider.status = State::Error;
                provider.message =
                    Some("Devin did not offer Ask mode. Check the program version.".to_owned());
                return;
            }
        }
        let current = info.current_model();
        let models = info.models();
        if !models.is_empty() {
            let old_default = provider.models.iter().find(|m| m.is_default == Some(true));
            let default = old_default
                .filter(|old| cwd.is_some() && models.iter().any(|m| m.id == old.slug))
                .map(|m| m.slug.as_str())
                .or(current);
            provider.models = models
                .into_iter()
                .map(|model| {
                    let active = Some(model.id.as_str()) == current;
                    let is_default = Some(model.id.as_str()) == default;
                    let previous = provider.models.iter().find(|m| m.slug == model.id);
                    let capabilities = if active {
                        Some(acp_options::model_choices(
                            &info.config_options,
                            previous.and_then(|m| m.capabilities.as_ref()),
                            cwd.is_some(),
                        ))
                    } else {
                        previous.and_then(|m| m.capabilities.clone())
                    };
                    ServerProviderModel {
                        is_default: is_default.then_some(true),
                        aliases: is_default.then(|| vec![vanish_acp::CLI_DEFAULT.to_owned()]),
                        supports_audio_input:
                            (info.agent["agentCapabilities"]["promptCapabilities"]["audio"] == true)
                                .then_some(true),
                        capabilities,
                        ..plain_model(&model.id, &model.name)
                    }
                })
                .collect();
        }
        if provider.models.is_empty() {
            provider.models.push(ServerProviderModel {
                is_default: Some(true),
                ..plain_model(vanish_acp::CLI_DEFAULT, "CLI default")
            });
        }
        provider.status = State::Ready;
        // Opening a session alone isn't proof of an authenticated account.
        provider.auth = snapshot::auth(Auth::Unknown);
        provider.message = None;
        if info.commands.is_array() {
            let mut skills = Vec::<ServerProviderSkill>::new();
            let commands = acp_options::commands_except_skills(&info.commands, |command| {
                let Some(name) = self.cli.skill_name(command) else {
                    return false;
                };
                if !skills.iter().any(|known| known.name == name) {
                    skills.push(ServerProviderSkill {
                        name: name.to_owned(),
                        description: command["description"].as_str().map(str::to_owned),
                        path: format!("acp://skill/{name}"),
                        scope: None,
                        enabled: true,
                        display_name: None,
                        short_description: None,
                        user_invocation_only: None,
                        user_invocable: Some(true),
                    });
                }
                true
            });
            if let Some(cwd) = cwd {
                let cwd = cwd.to_string_lossy();
                if provider.workspace_snapshots.iter().flatten().any(|known| {
                    known.cwd == cwd
                        && known.fallback_cwd.is_none()
                        && known.slash_commands_pending == Some(false)
                        && known.slash_commands == commands
                        && known.skills == skills
                }) {
                    return;
                }
                snapshot::put_workspace(
                    provider,
                    ServerProviderWorkspaceSnapshot {
                        cwd: cwd.into_owned(),
                        fallback_cwd: None,
                        checked_at: snapshot::now(),
                        slash_commands_pending: Some(false),
                        slash_commands: commands,
                        skills,
                        option_descriptors: None,
                        models: None,
                        models_pending: None,
                    },
                );
            } else {
                provider.slash_commands = commands;
                provider.skills = skills;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devin_account_check_distinguishes_signed_out_from_a_failed_command() {
        let status = |code, stdout: &str, stderr: &str| {
            devin_signed_out(Ok(process::Output {
                code: Some(code),
                stdout: stdout.into(),
                stderr: stderr.into(),
            }))
        };
        assert_eq!(status(0, "Not logged in.", ""), Ok(true));
        assert_eq!(status(1, "", "You are not signed in"), Ok(true));
        assert_eq!(status(0, "Logged in", ""), Ok(false));
        assert!(status(0, "", "").is_err());
        assert!(devin_signed_out(Err(process::RunError::Timeout)).is_err());
        assert!(
            !status(1, "", "private details")
                .unwrap_err()
                .contains("private details")
        );
    }
}
