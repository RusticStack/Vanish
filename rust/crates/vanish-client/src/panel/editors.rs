//! The programs that open a chat's folder: on this computer by asking its server, on another one
//! over SSH with an address the editor understands.

use std::fmt::Write;
use std::sync::Arc;

use vanish_contracts::{EditorId, LaunchEditorInput, LaunchEditorInputPosition, RemoteOpenTarget};

use crate::{ServerKey, ServerSnapshot};

/// How an editor takes a folder on another computer.
enum Remote {
    /// VS Code and what is made from it: its own scheme.
    Code(&'static str),
    Zed,
    /// JetBrains, by the code of the product.
    JetBrains(&'static str),
    No,
}

fn known(editor: EditorId) -> (&'static str, Remote) {
    use EditorId as Id;
    match editor {
        Id::Cursor => ("Cursor", Remote::Code("cursor")),
        Id::Trae => ("Trae", Remote::No),
        Id::Kiro => ("Kiro", Remote::No),
        Id::Vscode => ("VS Code", Remote::Code("vscode")),
        Id::VscodeInsiders => ("VS Code Insiders", Remote::Code("vscode-insiders")),
        Id::Vscodium => ("VSCodium", Remote::Code("vscodium")),
        Id::Zed => ("Zed", Remote::Zed),
        Id::Antigravity => ("Antigravity", Remote::No),
        Id::Idea => ("IntelliJ IDEA", Remote::JetBrains("IU")),
        Id::Aqua => ("Aqua", Remote::JetBrains("QA")),
        Id::Clion => ("CLion", Remote::JetBrains("CL")),
        Id::Datagrip => ("DataGrip", Remote::JetBrains("DB")),
        Id::Dataspell => ("DataSpell", Remote::JetBrains("DS")),
        Id::Goland => ("GoLand", Remote::JetBrains("GO")),
        Id::Phpstorm => ("PhpStorm", Remote::JetBrains("PS")),
        Id::Pycharm => ("PyCharm", Remote::JetBrains("PY")),
        Id::Rider => ("Rider", Remote::JetBrains("RD")),
        Id::Rubymine => ("RubyMine", Remote::JetBrains("RM")),
        Id::Rustrover => ("RustRover", Remote::JetBrains("RR")),
        Id::Webstorm => ("WebStorm", Remote::JetBrains("WS")),
        Id::FileManager => ("Files", Remote::No),
        Id::Devin => ("Devin", Remote::No),
    }
}

/// The name people know it by. The file manager's differs from system to system.
#[must_use]
pub fn label(editor: EditorId) -> &'static str {
    if editor == EditorId::FileManager && cfg!(windows) {
        return "File Explorer";
    }
    known(editor).0
}

/// Whether it can open a folder of another computer.
#[must_use]
pub fn is_remote(editor: EditorId) -> bool {
    !matches!(known(editor).1, Remote::No)
}

/// A line and a column of a file, from 1.
pub type Place = Option<(u64, u64)>;

/// What a path names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    Folder,
    File(Place),
}

/// What opens a path.
#[derive(Debug, Clone, PartialEq)]
pub enum Open {
    /// The server starts the editor on its own computer.
    Ask(LaunchEditorInput),
    /// This computer opens the address.
    Visit(String),
}

/// The editors that can open what is on a server, in the order to show them.
#[must_use]
pub fn choices(servers: &[Arc<ServerSnapshot>], server: &ServerKey) -> Vec<EditorId> {
    let Some(at) = servers.iter().find(|known| known.key == *server) else {
        return Vec::new();
    };
    let installed = |server: &ServerSnapshot| {
        server
            .config
            .as_ref()
            .map(|config| config.available_editors.clone())
    };
    if at.this_machine {
        return installed(at).unwrap_or_default();
    }
    if route(at).is_none() {
        return Vec::new();
    }
    // They run here and reach over, so only what is installed here counts.
    let here = servers.iter().find(|known| known.this_machine);
    match here.and_then(|here| installed(here)) {
        Some(editors) => editors.into_iter().filter(|id| is_remote(*id)).collect(),
        // Nobody can say what is installed here; VS Code is the likeliest.
        None => vec![EditorId::Vscode],
    }
}

/// How SSH reaches another computer, as far as its server knows.
#[must_use]
pub fn route(server: &ServerSnapshot) -> Option<&RemoteOpenTarget> {
    let config = server.config.as_ref()?;
    config.remote_open_targets.as_ref()?.first()
}

/// Opens a file or folder of a server. Fails with the text to show.
pub fn open(
    server: &ServerSnapshot,
    editor: EditorId,
    path: &str,
    what: Opened,
) -> Result<Open, String> {
    if server.this_machine {
        let place = match what {
            Opened::Folder => None,
            Opened::File(place) => place,
        };
        return Ok(Open::Ask(LaunchEditorInput {
            cwd: path.to_owned(),
            editor,
            position: Some(LaunchEditorInputPosition {
                line: place.map(|(line, _)| line),
                column: place.map(|(_, column)| column),
            }),
            project_root: None,
            reveal: None,
        }));
    }
    let route = route(server).ok_or_else(|| format!("No SSH route to {}.", server.label))?;
    // Only a position tells a file from a folder there.
    let place = match what {
        Opened::Folder => None,
        Opened::File(place) => place.or(Some((1, 1))),
    };
    remote_url(editor, &route.host, route.username.as_deref(), path, place)
        .map(Open::Visit)
        .ok_or_else(|| format!("{} cannot open files of another computer.", label(editor)))
}

/// The address with which an editor here opens a path of another computer over SSH; a file has a
/// place.
#[must_use]
pub fn remote_url(
    editor: EditorId,
    host: &str,
    user: Option<&str>,
    folder: &str,
    place: Place,
) -> Option<String> {
    let slashes = folder.replace('\\', "/");
    let mut path = String::new();
    // Drives of Windows (`C:\...`) read `/C:/...` there.
    for part in slashes.strip_prefix('/').unwrap_or(&slashes).split('/') {
        path.push('/');
        path.push_str(&encoded(part));
    }
    match known(editor).1 {
        Remote::No => None,
        Remote::JetBrains(product) => {
            let mut url = format!(
                "jetbrains://gateway/ssh/environment?h={}&launchIde=true&ideHint={product}&projectHint={}",
                encoded(host),
                encoded(&slashes),
            );
            if let Some(user) = user {
                url.push_str("&u=");
                url.push_str(&encoded(user));
            }
            Some(url)
        }
        Remote::Zed => {
            // Zed starts at the system drive.
            let path = path
                .strip_prefix("/C%3A")
                .or_else(|| path.strip_prefix("/c%3A"))
                .unwrap_or(&path);
            let user = user.map_or_else(String::new, |user| format!("{}@", encoded(user)));
            Some(format!("zed://ssh/{user}{}{path}", encoded(host)))
        }
        Remote::Code(scheme) => {
            let plain = user.map_or_else(|| host.to_owned(), |user| format!("{user}@{host}"));
            // The extension splits at "+", so a name with one goes as JSON in hex.
            let destination = if plain.contains('+') {
                let mut name = serde_json::json!({ "hostName": host });
                if let Some(user) = user {
                    name["user"] = user.into();
                }
                let mut hex = String::new();
                for byte in name.to_string().bytes() {
                    let _ = write!(hex, "{byte:02x}");
                }
                hex
            } else {
                encoded(&plain)
            };
            // Without a new window a folder takes the place of the one used last.
            let end = place.map_or_else(
                || "?windowId=_blank".to_owned(),
                |(line, column)| format!(":{line}:{column}"),
            );
            Some(format!(
                "{scheme}://vscode-remote/ssh-remote+{destination}{path}{end}"
            ))
        }
    }
}

/// As JavaScript's `encodeURIComponent`.
fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_of_another_computer_opens_over_ssh() {
        let url = |editor, user, folder| remote_url(editor, "studio", user, folder, None);
        assert_eq!(
            url(EditorId::Vscode, Some("dev"), "/home/dev/my app").as_deref(),
            Some(
                "vscode://vscode-remote/ssh-remote+dev%40studio/home/dev/my%20app?windowId=_blank"
            )
        );
        assert_eq!(
            url(EditorId::Cursor, None, "D:\\work").as_deref(),
            Some("cursor://vscode-remote/ssh-remote+studio/D%3A/work?windowId=_blank")
        );
        assert_eq!(
            url(EditorId::Zed, Some("dev"), "C:\\work").as_deref(),
            Some("zed://ssh/dev@studio/work")
        );
        assert_eq!(
            url(EditorId::Rider, None, "/srv/api").as_deref(),
            Some(
                "jetbrains://gateway/ssh/environment?h=studio&launchIde=true&ideHint=RD&projectHint=%2Fsrv%2Fapi"
            )
        );
        assert_eq!(url(EditorId::Kiro, None, "/srv"), None);
        assert_eq!(
            remote_url(EditorId::Vscode, "studio", None, "/srv/a.rs", Some((7, 2))).as_deref(),
            Some("vscode://vscode-remote/ssh-remote+studio/srv/a.rs:7:2")
        );
    }
}
