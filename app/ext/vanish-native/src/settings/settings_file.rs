//! The settings file of a server that cannot read it.

use nsh_core::prelude::*;
use vanish_client::{Client, ServerKey};

use super::area::{self, Area, At};

/// Why a server runs on defaults and saves no setting.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SettingsFileFault {
    /// The file, on that server.
    pub path: String,
    /// What is wrong in it.
    pub message: String,
}

thread_local! {
    static FAULT: Area<(), Option<SettingsFileFault>> = area::plain(|changes| changes.config, read);
}

fn read(client: &Client, at: &At, (): &()) -> Option<SettingsFileFault> {
    let server = client.server(&at.server)?;
    let failure = server.config.as_ref()?.settings_file_failure.as_ref()?;
    Some(SettingsFileFault {
        path: failure.path.clone(),
        message: failure.message.clone(),
    })
}

/// The settings file of a server.
#[module]
pub struct SettingsFile;

#[module]
impl SettingsFile {
    /// What is wrong with it, or null.
    pub fn now(server: String) -> Option<SettingsFileFault> {
        area::now(&FAULT, &At::server(server))
    }

    /// Hears every later state.
    pub fn on_change(
        server: String,
        #[args(fault)] listener: Callback<Option<SettingsFileFault>>,
    ) -> Stop {
        area::on_change(&FAULT, At::server(server), listener)
    }

    /// Opens a file with a fault in an editor of the server's computer.
    pub async fn open(server: String) -> Result<(), String> {
        area::open_file(ServerKey::new(server), |config| {
            Some(config.settings_file_failure.as_ref()?.path.clone())
        })
        .await
    }
}
