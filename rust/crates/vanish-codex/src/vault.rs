//! Protected files for the tokens OpenAI issued to this app.
//!
//! Windows encrypts them for the current user with DPAPI. Elsewhere only the owner may read
//! the file and its directory.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

#[cfg(windows)]
use crate::dpapi;

pub(crate) struct Vault {
    directory: PathBuf,
}

impl Vault {
    pub(crate) fn open(directory: &Path) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self {
            directory: directory.to_owned(),
        })
    }

    pub(crate) fn names(&self, suffix: &str) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.directory)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if let Some(stem) = name.strip_suffix(suffix) {
                names.push(stem.to_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    /// `None` when there is no such file.
    pub(crate) fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        let bytes = match fs::read(self.directory.join(name)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        #[cfg(windows)]
        let bytes = dpapi::unprotect(&bytes)?;
        Ok(Some(bytes))
    }

    /// Replaces a file in one step, so a crash leaves the old or the new content.
    pub(crate) fn write(&self, name: &str, plain: &[u8]) -> io::Result<()> {
        #[cfg(windows)]
        let bytes = dpapi::protect(plain)?;
        #[cfg(not(windows))]
        let bytes = plain.to_vec();
        let temporary = self
            .directory
            .join(format!("{name}.{}.tmp", std::process::id()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, self.directory.join(name))
    }

    pub(crate) fn remove(&self, name: &str) -> io::Result<()> {
        match fs::remove_file(self.directory.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}
