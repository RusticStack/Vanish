//! The server as a part of this computer: started when its person signs in and again after a crash,
//! whether the app is open or not. Off until somebody chooses it.
//!
//! The computer's own means do it: a unit of the account's systemd on Linux, a task of the
//! account on Windows. Neither needs an administrator, and neither knows the other's folders: a
//! data folder has a service of its own.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(target_os = "linux"))]
mod windows;

use std::path::PathBuf;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use linux as computer;
#[cfg(not(target_os = "linux"))]
use windows as computer;

use crate::{Launch, LaunchError, held};

/// The exit code of a server that found another one in its data folder. Starting it again would
/// not help.
pub const FOLDER_TAKEN: u8 = 3;
/// The exit code of a server that made way for a newer version. Any but 0 and `FOLDER_TAKEN`
/// makes the service start it again, as after a crash.
pub const REPLACED: u8 = 4;

const FIRST_PAUSE: Duration = Duration::from_secs(5);
const LONGEST_PAUSE: Duration = Duration::from_secs(5 * 60);
/// A server that ran this long did not end because of how it was started.
const RAN_WELL: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// This computer cannot do it. Says why.
    Unavailable(String),
    Off,
    On,
    /// Set up, but somebody switched it off in the computer's own settings, or it failed. Says
    /// what to do.
    Broken(String),
}

/// The background service of a data folder.
#[derive(Debug, Clone, Copy)]
pub struct Service<'a>(pub(super) &'a Launch);

/// FNV-1a: the same for a folder in every version of this program.
fn short_hash(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

impl Service<'_> {
    /// Tells the services of several data folders apart. The usual one has none.
    fn suffix(self) -> Option<String> {
        let real = |folder: PathBuf| folder.canonicalize().unwrap_or(folder);
        let folder = real(self.0.base_dir.clone());
        let usual = std::env::home_dir().map(|home| real(home.join(".vanish")));
        let text = folder.to_string_lossy();
        let text = if cfg!(windows) {
            text.to_lowercase()
        } else {
            text.into_owned()
        };
        (usual.as_ref() != Some(&folder)).then(|| format!("{:08x}", short_hash(&text)))
    }

    /// Whether it was chosen. Looks for one file, so it may be asked at any time.
    #[must_use]
    pub fn is_chosen(self) -> bool {
        computer::definition(self).is_ok_and(|file| file.is_file())
    }

    /// What the computer says about it.
    #[must_use]
    pub fn state(self) -> State {
        match computer::missing(self) {
            Some(why) => State::Unavailable(why),
            None if self.is_chosen() => computer::state(self),
            None => State::Off,
        }
    }

    /// From now on the server starts with this computer. One that runs already goes on; without
    /// one it is started, and this returns once it is ready.
    ///
    /// # Errors
    /// For the user: why this computer cannot do it, or why the server does not start.
    pub fn install(self) -> Result<(), String> {
        if !self.0.program.is_file() {
            return Err(LaunchError::Missing(self.0.program.clone()).to_string());
        }
        if let Some(why) = computer::missing(self) {
            return Err(why);
        }
        std::fs::create_dir_all(self.0.state_dir()).map_err(|error| error.to_string())?;
        computer::install(self)?;
        if held(&self.0.state_dir()).unwrap_or(false) {
            return Ok(());
        }
        self.0.ensure().map(drop).map_err(|error| error.to_string())
    }

    /// The server no longer starts with this computer. One that runs goes on until it is ended.
    ///
    /// # Errors
    /// For the user: what the computer said.
    pub fn remove(self) -> Result<(), String> {
        if self.is_chosen() {
            computer::remove(self)
        } else {
            Ok(())
        }
    }

    pub(super) fn start(self) -> Result<(), String> {
        computer::start(self)
    }
}

/// Runs the server until it ends in order, and again after a crash: for the task of Windows, which
/// only notices when a program cannot be started at all.
pub fn keep(launch: &Launch) {
    let mut port = launch.port;
    let mut pause = FIRST_PAUSE;
    loop {
        let started = Instant::now();
        let ended = launch
            .spawn(port, true)
            .and_then(|mut server| server.wait().map_err(LaunchError::Start));
        let code = ended.ok().and_then(|status| status.code());
        if code == Some(0) || code == Some(FOLDER_TAKEN.into()) {
            return;
        }
        if started.elapsed() > RAN_WELL {
            (port, pause) = (launch.port, FIRST_PAUSE);
        } else if port != 0 && !crate::is_free(port) {
            port = 0;
            continue;
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(LONGEST_PAUSE);
        // Somebody may have switched it off meanwhile, or the app started a server.
        if !launch.service().is_chosen() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_has_a_service_of_its_own() {
        assert_eq!(short_hash(""), 0x811c_9dc5);
        assert_eq!(short_hash("foobar"), 0xbf9c_f968);
        let suffix = |base_dir: PathBuf| {
            let launch = Launch {
                program: "vanish".into(),
                base_dir,
                port: 0,
            };
            launch.service().suffix()
        };
        let home = std::env::home_dir().unwrap();
        assert_eq!(suffix(home.join(".vanish")), None);
        let (one, two) = (suffix("/srv/one".into()), suffix("/srv/two".into()));
        assert!(one.is_some() && one != two);
    }
}
