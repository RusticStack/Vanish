//! Installing a provider's program with its vendor's own installer, only when the user asks.
//! Replaces `VendorCliInstallation.ts`, `providerInstallation.ts` and `vendorCliInstall.ts`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::watch;
use tokio::task::AbortHandle;
use vanish_contracts::{
    ProviderInstallState, ProviderInstallStatePhase as Phase, ProviderInstallStateSource,
    ProviderInstanceId, ProviderSetupError,
};

use crate::auth::setup_error;
use crate::env::Env;
use crate::instances::Driver;
use crate::process::{self, RunError, Tree};
use crate::registry::{Account, Providers, lock};
use crate::version;

const SCRIPT_LIMIT: Duration = Duration::from_secs(15 * 60);
const VERSION_LIMIT: Duration = Duration::from_secs(30);

/// The command each vendor documents for its own installer.
fn script(driver: Driver) -> Option<&'static str> {
    Some(match (driver, cfg!(windows)) {
        (Driver::Claude, true) => "irm https://claude.ai/install.ps1 | iex",
        (Driver::Claude, false) => "curl -fsSL https://claude.ai/install.sh | bash",
        (Driver::Codex, true) => {
            "$env:CODEX_NON_INTERACTIVE='1'; irm https://chatgpt.com/codex/install.ps1 | iex"
        }
        (Driver::Codex, false) => {
            "curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=1 sh"
        }
        (Driver::Antigravity, true) => "irm https://antigravity.google/cli/install.ps1 | iex",
        (Driver::Antigravity, false) => {
            "curl -fsSL https://antigravity.google/cli/install.sh | bash"
        }
        (Driver::Replay, _) => return None,
    })
}

fn shell(script: &str, env: &Env, folder: &Path) -> Command {
    let (program, arguments): (&str, &[&str]) = if cfg!(windows) {
        (
            "powershell.exe",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ],
        )
    } else {
        ("/bin/sh", &["-c", script])
    };
    process::command(&process::find(program, env), arguments, env, folder)
}

fn idle(driver: Driver) -> ProviderInstallState {
    ProviderInstallState {
        driver: driver.id(),
        operation_id: None,
        phase: Phase::Idle,
        downloaded_bytes: 0,
        total_bytes: None,
        version: None,
        installed_version: None,
        executable_path: None,
        source: None,
        can_remove: false,
        message: None,
    }
}

#[derive(Debug)]
struct Install {
    state: watch::Sender<ProviderInstallState>,
    running: Mutex<Option<(String, AbortHandle)>>,
}

/// The installation of each program.
#[derive(Debug)]
pub(crate) struct Installs {
    drivers: [(Driver, Install); 3],
    /// Runs instead of the vendor's installer. Only tests set it.
    #[cfg(test)]
    pub(crate) script: Mutex<Option<String>>,
}

impl Default for Installs {
    fn default() -> Self {
        let install = |driver| {
            (
                driver,
                Install {
                    state: watch::Sender::new(idle(driver)),
                    running: Mutex::default(),
                },
            )
        };
        Self {
            drivers: [
                install(Driver::Codex),
                install(Driver::Claude),
                install(Driver::Antigravity),
            ],
            #[cfg(test)]
            script: Mutex::default(),
        }
    }
}

impl Installs {
    fn get(&self, driver: Driver) -> Option<&Install> {
        self.drivers
            .iter()
            .find(|(known, _)| *known == driver)
            .map(|(_, install)| install)
    }

    fn script(&self, driver: Driver) -> Option<String> {
        #[cfg(test)]
        if let Some(script) = lock(&self.script).clone() {
            return Some(script);
        }
        script(driver).map(str::to_owned)
    }
}

impl Install {
    fn change(&self, operation: &str, change: impl FnOnce(&mut ProviderInstallState)) {
        self.state.send_if_modified(|state| {
            let same = state.operation_id.as_deref() == Some(operation);
            if same {
                change(state);
            }
            same
        });
    }
}

/// The program an account would start and its version.
async fn find(account: &Account, name: &str) -> Result<(PathBuf, Option<String>), String> {
    let env = crate::env::for_probe(account.environment());
    let program = account.executable();
    let output = process::run(
        process::command(&program, &["--version"], &env, &std::env::temp_dir()),
        VERSION_LIMIT,
    )
    .await;
    match output {
        Ok(output) if output.code == Some(0) => Ok((
            program,
            version::first_in(&format!("{}\n{}", output.stdout, output.stderr)),
        )),
        Err(RunError::NotFound) => Err(format!(
            "The {name} installer finished, but Vanish cannot find the CLI."
        )),
        _ => Err(format!("The {name} CLI was installed but does not start.")),
    }
}

impl Providers {
    fn installable(
        &self,
        id: &ProviderInstanceId,
        operation: &str,
    ) -> Result<(Arc<Account>, &Install), ProviderSetupError> {
        let account = self.account(id).ok_or_else(|| {
            setup_error(
                id,
                operation,
                "This provider instance is no longer available.",
            )
        })?;
        match self.0.installs.get(account.driver()) {
            Some(install) => Ok((account, install)),
            None => Err(setup_error(
                id,
                operation,
                "This provider has nothing to install.",
            )),
        }
    }

    /// Runs the vendor's installer for an account's program, unless a working one is there.
    ///
    /// # Errors
    ///
    /// What to tell the user.
    pub fn start_install(
        &self,
        id: &ProviderInstanceId,
    ) -> Result<ProviderInstallState, ProviderSetupError> {
        let (account, install) = self.installable(id, "install")?;
        if !account.can_install() {
            let detail = "This instance uses a custom executable. Clear its binary path to manage installation in Vanish.";
            return Err(setup_error(id, "install", detail));
        }
        let mut running = lock(&install.running);
        let current = install.state.borrow().clone();
        let ended = matches!(
            current.phase,
            Phase::Idle | Phase::Succeeded | Phase::Failed | Phase::Cancelled
        );
        if !ended {
            return Ok(current);
        }
        let operation = crate::random_id().map_err(|error| {
            tracing::error!(%error, "no random numbers");
            setup_error(
                id,
                "install",
                "Could not start the installation. Try again.",
            )
        })?;
        let state = ProviderInstallState {
            operation_id: Some(operation.clone()),
            phase: Phase::Verifying,
            message: Some(format!("Checking for {}.", account.driver().display_name())),
            ..idle(account.driver())
        };
        install.state.send_replace(state.clone());
        let task = tokio::spawn(self.clone().install(account, operation.clone()));
        *running = Some((operation, task.abort_handle()));
        Ok(state)
    }

    async fn install(self, account: Arc<Account>, operation: String) {
        let Some(install) = self.0.installs.get(account.driver()) else {
            return;
        };
        let result = self.run_installer(&account, install, &operation).await;
        install.change(&operation, |state| match &result {
            Ok((program, version)) => {
                state.phase = Phase::Succeeded;
                state.source = Some(Some(ProviderInstallStateSource::Local));
                state.executable_path = Some(Some(program.to_string_lossy().into_owned()));
                state.installed_version.clone_from(version);
                state.version.clone_from(version);
                state.message = None;
            }
            Err(message) => {
                state.phase = Phase::Failed;
                state.message = Some(message.clone());
            }
        });
        if result.is_ok() {
            self.refresh_driver(account.driver()).await;
        }
    }

    async fn run_installer(
        &self,
        account: &Account,
        install: &Install,
        operation: &str,
    ) -> Result<(PathBuf, Option<String>), String> {
        let name = account.driver().display_name();
        if let Ok(found) = find(account, name).await {
            return Ok(found);
        }
        install.change(operation, |state| {
            state.phase = Phase::Downloading;
            state.message = Some(format!("Running the {name} installer."));
        });
        let script = self
            .0
            .installs
            .script(account.driver())
            .ok_or("This provider has nothing to install.")?;
        // The vendor's script gets no question answered: without input it stops instead of waiting.
        let command = shell(&script, account.environment(), &self.0.options.folder);
        let code = {
            let program = self.program(account.driver());
            let _changing = match program {
                Some(program) => Some(program.write().await),
                None => None,
            };
            let tree = Tree::spawn(command).map_err(|error| {
                tracing::warn!(%error, "the installer did not start");
                format!("Could not run the {name} installer.")
            })?;
            tokio::time::timeout(SCRIPT_LIMIT, tree.finish(|_| {}))
                .await
                .map_err(|_| format!("The {name} installer took too long and was stopped."))?
                .map_err(|error| {
                    tracing::warn!(%error, "the installer broke off");
                    format!("Could not run the {name} installer.")
                })?
        };
        match code.code {
            Some(0) => {}
            Some(code) => return Err(format!("The {name} installer failed (exit code {code}).")),
            None => return Err(format!("Could not run the {name} installer.")),
        }
        install.change(operation, |state| {
            state.phase = Phase::Verifying;
            state.message = Some(format!("Checking the new {name} CLI."));
        });
        find(account, name).await
    }

    /// Stops an installation with everything its installer started.
    ///
    /// # Errors
    ///
    /// When it is not the present one.
    pub fn cancel_install(
        &self,
        id: &ProviderInstanceId,
        operation: &str,
    ) -> Result<ProviderInstallState, ProviderSetupError> {
        let (_, install) = self.installable(id, "cancel")?;
        let running = lock(&install.running).take_if(|(known, _)| known == operation);
        if let Some((_, task)) = running {
            task.abort();
            install.change(operation, |state| {
                if !matches!(state.phase, Phase::Succeeded | Phase::Failed) {
                    state.phase = Phase::Cancelled;
                    state.message = Some("Installation cancelled.".to_owned());
                }
            });
        }
        let state = install.state.borrow().clone();
        if state.operation_id.as_deref() != Some(operation) {
            let detail =
                "This installation is no longer current. Refresh its status before cancelling.";
            return Err(setup_error(id, "cancel", detail));
        }
        Ok(state)
    }

    /// Follows the installation of an account's program.
    ///
    /// # Errors
    ///
    /// When the account is gone or has no program.
    pub fn install_states(
        &self,
        id: &ProviderInstanceId,
    ) -> Result<watch::Receiver<ProviderInstallState>, ProviderSetupError> {
        Ok(self.installable(id, "subscribe")?.1.state.subscribe())
    }

    /// Programs belong to the user and their vendors, so none is removed from here.
    #[must_use]
    pub fn remove_install(&self, id: &ProviderInstanceId) -> ProviderSetupError {
        let detail = "Vanish did not install this CLI, so it cannot remove it. Use the vendor's uninstall steps.";
        setup_error(id, "remove", detail)
    }
}
