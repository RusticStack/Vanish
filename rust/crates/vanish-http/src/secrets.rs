//! The stored server secrets: one file each in the secrets folder.
//!
//! On Unix the folder is `0700` and the files `0600`. On Windows they are protected only by the
//! access list they inherit from the user's profile, as in the TypeScript server.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("Refused secret {name}: a secret name cannot contain a path separator.")]
    BadName { name: String },
    #[error("Failed to {action} secret {name}.")]
    Io {
        action: &'static str,
        name: String,
        source: io::Error,
    },
}

#[derive(Debug, Clone)]
pub struct SecretStore {
    dir: PathBuf,
}

impl SecretStore {
    /// Opens the store, creating the folder.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, SecretError> {
        let dir = dir.into();
        let failed = |source| SecretError::Io {
            action: "create the folder for",
            name: dir.display().to_string(),
            source,
        };
        fs::create_dir_all(&dir).map_err(failed)?;
        set_mode(&dir, 0o700).map_err(failed)?;
        Ok(Self { dir })
    }

    fn path(&self, name: &str) -> Result<PathBuf, SecretError> {
        // ':' would name an alternate stream on Windows.
        if name.is_empty() || name.contains(['/', '\\', '\0', ':']) {
            return Err(SecretError::BadName {
                name: name.to_owned(),
            });
        }
        Ok(self.dir.join(format!("{name}.bin")))
    }

    pub fn get(&self, name: &str) -> Result<Option<Vec<u8>>, SecretError> {
        match fs::read(self.path(name)?) {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(io_error("read", name, source)),
        }
    }

    /// Writes a secret, replacing any earlier value in one step.
    pub fn set(&self, name: &str, value: &[u8]) -> Result<(), SecretError> {
        let path = self.path(name)?;
        let temporary = self.temporary(&path, value, name)?;
        fs::rename(&temporary, &path).map_err(|source| {
            let _ = fs::remove_file(&temporary);
            io_error("persist", name, source)
        })
    }

    fn temporary(&self, path: &Path, value: &[u8], name: &str) -> Result<PathBuf, SecretError> {
        static WRITES: AtomicU64 = AtomicU64::new(0);
        let write = WRITES.fetch_add(1, Ordering::Relaxed);
        let temporary = path.with_extension(format!("bin.{}.{write}.tmp", std::process::id()));
        let written = (|| {
            let mut options = fs::OpenOptions::new();
            // A leftover of an earlier run with this number is overwritten.
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&temporary)?;
            file.write_all(value)?;
            file.sync_all()
        })();
        match written {
            Ok(()) => Ok(temporary),
            Err(source) => {
                let _ = fs::remove_file(&temporary);
                Err(io_error("persist", name, source))
            }
        }
    }

    pub fn remove(&self, name: &str) -> Result<(), SecretError> {
        match fs::remove_file(self.path(name)?) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(io_error("remove", name, source)),
        }
    }
}

fn io_error(action: &'static str, name: &str, source: io::Error) -> SecretError {
    SecretError::Io {
        action,
        name: name.to_owned(),
        source,
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}
