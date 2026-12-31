//! The list on disk.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use vanish_ssh::SshTarget;

/// The id of this computer.
pub const LOCAL: &str = "local";
const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Kind {
    Local,
    /// Known by its name in the tailnet; the address is where it was last seen.
    Tailscale {
        name: String,
        address: String,
        os: String,
    },
    Ssh {
        target: SshTarget,
        /// The local end of the last tunnel.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
    },
    /// A WSL distribution of this computer.
    Wsl {
        distribution: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
    },
}

impl Kind {
    /// What `vanish-ssh` connects to, and the last local port.
    pub fn target(&self) -> Option<(SshTarget, Option<u16>)> {
        match self {
            Self::Local | Self::Tailscale { .. } => None,
            Self::Ssh { target, port } => Some((target.clone(), *port)),
            Self::Wsl { distribution, port } => {
                Some((SshTarget::distribution(distribution), *port))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SavedMachine {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<String>,
    #[serde(flatten)]
    pub kind: Kind,
    /// Empty: the computer's own name.
    #[serde(default)]
    pub label: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default = "normal")]
    pub weight: u8,
}

fn yes() -> bool {
    true
}

fn normal() -> u8 {
    50
}

impl SavedMachine {
    pub fn new(id: String, kind: Kind) -> Self {
        Self {
            id,
            environment_id: None,
            kind,
            label: String::new(),
            enabled: true,
            pinned: false,
            weight: normal(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Saved {
    version: u32,
    /// Tells this installation of the app from others that use the same SSH server.
    pub launcher_id: String,
    #[serde(default)]
    pub load_balancing: bool,
    pub machines: Vec<SavedMachine>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            version: VERSION,
            launcher_id: uuid::Uuid::new_v4().simple().to_string(),
            load_balancing: false,
            machines: vec![SavedMachine::new(LOCAL.to_owned(), Kind::Local)],
        }
    }
}

/// The saved list, a new one when there is none, or why it cannot be read.
pub(crate) fn read(file: &Path) -> Result<Saved, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Saved::default()),
        Err(error) => return Err(error.to_string()),
    };
    let mut saved: Saved = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    if saved.version > VERSION {
        return Err("it was written by a newer version of Vanish".to_owned());
    }
    if !saved.machines.iter().any(|machine| machine.id == LOCAL) {
        saved
            .machines
            .insert(0, SavedMachine::new(LOCAL.to_owned(), Kind::Local));
    }
    Ok(saved)
}

/// Writes beside the file and renames, so that a crash leaves the old or the new list.
pub(crate) fn write(file: &Path, saved: &Saved) -> io::Result<()> {
    use std::io::Write as _;

    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let partial = file.with_extension(format!("{}.partial", uuid::Uuid::new_v4().simple()));
    let mut output = std::fs::File::create_new(&partial)?;
    let result = (|| {
        output.write_all(&serde_json::to_vec_pretty(saved)?)?;
        output.sync_all()?;
        drop(output);
        std::fs::rename(&partial, file)?;
        #[cfg(unix)]
        if let Some(folder) = file.parent().filter(|path| !path.as_os_str().is_empty()) {
            std::fs::File::open(folder)?.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(partial);
    }
    result
}
