//! The browser tools (`preview_*`). The server answers them; here is who may use them.

use serde_json::{Map, Value};
use vanish_contracts::{PreviewAutomationUnavailableError, ProjectId, ServerSettings, lit};

use crate::caller::Call;
use crate::error::ToolError;
use crate::host::{Browser, BrowserAnswer, Host};

/// The browser, for the agents of `project` while the user lets them.
pub(crate) fn browser_for<'a>(
    host: &'a dyn Host,
    settings: &ServerSettings,
    project: &ProjectId,
) -> Option<&'a dyn Browser> {
    let own = settings.project_settings_overrides.get(project);
    own.and_then(|project| project.enable_agent_browser_access)
        .unwrap_or(settings.enable_agent_browser_access)
        .then(|| host.browser())
        .flatten()
}

impl Call<'_> {
    /// Asks the setting with every call, so that switching it off counts at once.
    pub(crate) async fn browse(
        &self,
        input: Map<String, Value>,
    ) -> Result<BrowserAnswer, ToolError> {
        let shell = self.chat().await?;
        let settings = self.env().settings.settings();
        let browser = browser_for(&*self.mcp.host, &settings, &shell.project_id);
        let (Some(browser), Some(origin)) = (browser, self.caller.asker.chat()) else {
            let error = PreviewAutomationUnavailableError {
                tag: lit::PreviewAutomationUnavailableError,
                capability: lit::Preview,
                environment_id: self.mcp.host.environment_id(),
                thread_id: Some(shell.id),
                provider_session_id: None,
                provider_instance_id: None,
            };
            return Err(ToolError::Text(error.to_string()));
        };
        let input = Value::Object(input);
        Ok(browser.call(origin, &self.tool.name, input).await)
    }
}
