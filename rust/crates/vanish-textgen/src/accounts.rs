//! The accounts of the running server.

use std::path::Path;
use std::sync::Arc;

use vanish_contracts::{ModelSelection, ServerProvider, ServerSettings};
use vanish_providers::registry::Providers;
use vanish_settings::settings::Settings;

use crate::{Accounts, Antigravity, Claude, Opened, Program};

/// The user's accounts and settings, as the server has them.
pub struct ServerAccounts {
    pub providers: Providers,
    pub settings: Arc<Settings>,
}

impl Accounts for ServerAccounts {
    fn snapshots(&self) -> Arc<[ServerProvider]> {
        self.providers.snapshots()
    }

    fn settings(&self) -> Result<Arc<ServerSettings>, String> {
        self.settings.get().map_err(|error| error.to_string())
    }

    async fn open(
        &self,
        selection: &ModelSelection,
        cwd: &Path,
        project: &Path,
    ) -> Result<Opened, String> {
        let id = &selection.instance_id;
        // First: an update that is under way may move the program.
        let hold = self.providers.use_program(id).await;
        let missing = || format!("No provider instance registered for id '{id}'.");
        let account = self.providers.account(id).ok_or_else(missing)?;
        let program = if let Some(claude) = account.claude() {
            let options = selection
                .options
                .as_ref()
                .map_or(&[][..], |options| options.0.as_slice());
            let model = claude.catalog(Some(cwd)).compile(&selection.model, options);
            let settings = claude.launch_settings(Some(project));
            Program::Claude(Claude {
                executable: claude.executable(),
                env: claude.account().environment(),
                model: model.api_model,
                effort: model.effort,
                thinking: model.thinking,
                fast_mode: model.fast_mode == Some(true),
                ultracode: model.ultracode,
                settings: settings.map_err(|error| error.to_string())?,
            })
        } else if let Some(codex) = account.codex() {
            let launch = codex.ready(cwd).await;
            Program::Codex(launch.map_err(|error| error.to_string())?)
        } else if let Some(agy) = account.antigravity() {
            let unusable = || "This Antigravity account cannot be started.".to_owned();
            Program::Antigravity(Antigravity {
                launch: agy.launch()?,
                settings: agy.gemini_folder().ok_or_else(unusable)?,
                data: agy.data_folder().ok_or_else(unusable)?,
                default_model: agy.default_model(),
            })
        } else {
            return Err(missing());
        };
        Ok(Opened {
            program,
            hold: Box::new(hold),
        })
    }
}
