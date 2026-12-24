//! The programs that open files and folders. `vanish_client::panel::editors` knows them.

use nsh_core::prelude::*;
use vanish_client::ServerKey;
use vanish_client::contracts::{EditorId, LaunchEditorInput, methods};
use vanish_client::panel::editors::{self, Open, Opened};

use crate::live;

/// A program that opens files.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct EditorChoice {
    /// Its name in the protocol; `file-manager` is the system's own.
    pub id: String,
    /// The name people know it by.
    pub name: String,
}

/// The programs that open files and folders of a server.
#[module]
pub struct Editors;

#[module]
impl Editors {
    /// Those that can open what is on this server, in the order to show them.
    pub async fn list(server: String) -> Result<Vec<EditorChoice>, String> {
        let client = live::client().ok_or("Not connected to a server.")?;
        let server = ServerKey::new(server);
        let servers = client.servers();
        let known = servers
            .iter()
            .any(|known| known.key == server && known.config.is_some());
        if !known {
            return Err("The server did not answer yet.".to_owned());
        }
        Ok(editors::choices(&servers, &server)
            .into_iter()
            .map(|editor| EditorChoice {
                id: editor.to_string(),
                name: editors::label(editor).to_owned(),
            })
            .collect())
    }

    /// Opens a folder, or with `file` a file, by its whole path. Gives the address that this
    /// computer has to open, or null when the server did it.
    pub async fn open(
        server: String,
        path: String,
        editor: String,
        file: bool,
        line: Option<u32>,
        column: Option<u32>,
    ) -> Result<Option<String>, String> {
        let editor: EditorId = editor
            .parse()
            .map_err(|_| "Vanish does not know this editor.".to_owned())?;
        let place = line.map(|line| (line.into(), column.unwrap_or(1).into()));
        let what = if file {
            Opened::File(place)
        } else {
            Opened::Folder
        };
        let server = ServerKey::new(server);
        let open = live::client()
            .and_then(|client| client.server(&server))
            .ok_or_else(|| "Not connected to a server.".to_owned())
            .and_then(|server| editors::open(&server, editor, &path, what))?;
        match open {
            Open::Visit(address) => Ok(Some(address)),
            Open::Ask(input) => {
                live::command(|client| client.call::<methods::ShellOpenInEditor>(server, &input))
                    .await?;
                Ok(None)
            }
        }
    }

    /// Shows a file selected in the file manager.
    pub async fn reveal(server: String, path: String) -> Result<(), String> {
        let input = LaunchEditorInput {
            cwd: path,
            editor: EditorId::FileManager,
            position: None,
            project_root: None,
            reveal: Some(true),
        };
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ShellOpenInEditor>(server, &input)).await
    }
}
