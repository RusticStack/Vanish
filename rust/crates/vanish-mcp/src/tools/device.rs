//! The device tools (`device_*`). The server answers them; here is who may use them.

use serde_json::{Map, Value};
use vanish_contracts::{ProjectId, ServerSettings};

use crate::caller::Call;
use crate::error::ToolError;
use crate::host::{Devices, Host, HostAnswer};

const OFF: &str = "Device tools are off. If the task needs an Android device, ask the user to turn on \"Use devices\" and \"Agents can use devices\" in Settings > Devices.";

/// The devices, for the agents of `project` while the user lets them.
pub(crate) fn devices_for<'a>(
    host: &'a dyn Host,
    settings: &ServerSettings,
    project: &ProjectId,
) -> Option<&'a dyn Devices> {
    let own = settings.project_settings_overrides.get(project);
    let allowed = own
        .and_then(|project| project.enable_agent_device_access)
        .unwrap_or(settings.enable_agent_device_access);
    (settings.enable_device_support && allowed)
        .then(|| host.devices())
        .flatten()
}

impl Call<'_> {
    /// Asks the settings with every call, so that switching devices off counts at once.
    pub(crate) async fn use_device(
        &self,
        input: Map<String, Value>,
    ) -> Result<HostAnswer, ToolError> {
        let shell = self.reads().await?;
        let settings = self.env().settings.settings();
        let Some(devices) = devices_for(&*self.mcp.host, &settings, &shell.project_id) else {
            return Err(ToolError::Text(OFF.to_owned()));
        };
        let input = Value::Object(input);
        Ok(devices
            .call(&self.caller.origin, &self.tool.name, input)
            .await)
    }
}
