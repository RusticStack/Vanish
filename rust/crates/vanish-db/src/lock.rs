//! One server per data folder.
//!
//! The operating system drops the lock when the process ends, however it ends. Nothing has to
//! watch for the lock being deleted: Windows refuses to delete the open file, and on Unix the
//! folder itself is locked.

use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error(
        "A Vanish server already owns {dir}. Stop that server, or use a separate Vanish home and pair \
         with it, then retry. No server was stopped."
    )]
    Owned { dir: String },
    #[error("Failed to lock the data folder {dir}: {source}")]
    Io { dir: String, source: io::Error },
}

/// Held for as long as the server runs.
#[derive(Debug)]
pub struct OwnerLock {
    _file: File,
}

impl OwnerLock {
    /// Claims `dir`, creating it if needed.
    pub fn claim(dir: &Path) -> Result<Self, LockError> {
        let error = |source| LockError::Io {
            dir: dir.display().to_string(),
            source,
        };
        std::fs::create_dir_all(dir).map_err(error)?;
        let file = open(dir, true).map_err(error)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(LockError::Owned {
                dir: dir.display().to_string(),
            }),
            Err(TryLockError::Error(source)) => Err(error(source)),
        }
    }

    /// Whether a server holds `dir` now. Creates nothing.
    pub fn is_held(dir: &Path) -> Result<bool, LockError> {
        let error = |source| LockError::Io {
            dir: dir.display().to_string(),
            source,
        };
        let file = match open(dir, false) {
            Ok(file) => file,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(source) => return Err(error(source)),
        };
        // Shared, so that two checks never read each other as a server.
        match file.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(source)) => Err(error(source)),
        }
    }
}

#[cfg(windows)]
fn open(dir: &Path, create: bool) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt as _;

    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        // Without delete sharing the file cannot be removed or renamed while it is open.
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(dir.join("server-owner.lock"))
}

#[cfg(unix)]
fn open(dir: &Path, _create: bool) -> io::Result<File> {
    File::open(dir)
}
