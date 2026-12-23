//! The Unix socket a server reached over SSH listens on: for this account only, so that other
//! accounts and services of a shared machine cannot use it.

use std::fs::{self, File, Permissions, TryLockError};
use std::io;
use std::os::unix::fs::{FileTypeExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use socket2::{Domain, SockAddr, Socket, Type};
use tokio::net::UnixListener;

use crate::server::{BACKLOG, ListenError};

/// The socket's file, removed when this is dropped.
pub(crate) struct SocketFile {
    path: PathBuf,
    /// Held for as long as the socket is served, so that of two servers starting at once neither
    /// takes the other's new socket for a stale one.
    _lock: File,
}

impl Drop for SocketFile {
    fn drop(&mut self) {
        // Gone already is as good.
        let _ = fs::remove_file(&self.path);
    }
}

/// A socket at `path` with mode `0600`. A socket file nobody listens on is replaced; anything else
/// that is there is left alone.
pub(crate) fn listen(path: &Path) -> Result<(UnixListener, SocketFile), ListenError> {
    let failed = |source| ListenError::Socket {
        path: path.to_path_buf(),
        source,
    };
    let in_use = || ListenError::SocketInUse {
        path: path.to_path_buf(),
    };
    let address = SockAddr::unix(path).map_err(|_| {
        failed(io::Error::new(
            io::ErrorKind::InvalidInput,
            "its path is longer than the 107 bytes a Unix socket allows",
        ))
    })?;

    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    let lock = File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(lock)
        .map_err(failed)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(in_use()),
        Err(TryLockError::Error(error)) => return Err(failed(error)),
    }

    match fs::symlink_metadata(path) {
        Ok(found) if !found.file_type().is_socket() => {
            return Err(failed(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "a file that is not a socket is there",
            )));
        }
        Ok(_) => match UnixStream::connect(path) {
            Ok(_) => return Err(in_use()),
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                fs::remove_file(path).map_err(failed)?;
            }
            Err(error) => return Err(failed(error)),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(failed(error)),
    }

    let socket = Socket::new(Domain::UNIX, Type::STREAM, None).map_err(failed)?;
    socket.set_nonblocking(true).map_err(failed)?;
    socket.bind(&address).map_err(failed)?;
    let file = SocketFile {
        path: path.to_path_buf(),
        _lock: lock,
    };
    // Nobody can connect before `listen`, so nobody gets in before the mode is set.
    fs::set_permissions(path, Permissions::from_mode(0o600)).map_err(failed)?;
    socket.listen(BACKLOG).map_err(failed)?;
    let listener = UnixListener::from_std(socket.into()).map_err(failed)?;
    Ok((listener, file))
}
