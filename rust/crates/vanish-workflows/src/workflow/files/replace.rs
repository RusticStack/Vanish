//! Other editors do not take the server's lock. Check the file actually displaced
//! by the replacement before giving up the only remaining copy of it.

use std::io;
use std::path::{Path, PathBuf};

use super::read;

pub(super) fn checked(
    path: &Path,
    file: tempfile::NamedTempFile,
    reviewed: &str,
    source: &str,
) -> io::Result<bool> {
    let (_, staged) = file.keep()?;
    let previous = match exchange(path, &staged) {
        Ok(previous) => previous,
        Err(error) => {
            let _ = std::fs::remove_file(staged);
            return if error.kind() == io::ErrorKind::NotFound {
                Ok(false)
            } else {
                Err(error)
            };
        }
    };
    if read(&previous).is_ok_and(|text| text == reviewed || text == source) {
        std::fs::remove_file(previous)?;
        return Ok(true);
    }

    // Put the unseen version back. If another writer races this step too,
    // keep their file by name instead of trying to swap indefinitely.
    if read(path).is_ok_and(|text| text == source) {
        let displaced = exchange(path, &previous).map_err(|error| {
            io::Error::other(format!(
                "{error} The other version was kept at {}.",
                previous.display()
            ))
        })?;
        if read(&displaced).is_ok_and(|text| text == source) {
            std::fs::remove_file(displaced)?;
            return Ok(false);
        }
        return Err(kept(&displaced));
    }
    Err(kept(&previous))
}

fn kept(path: &Path) -> io::Error {
    io::Error::other(format!(
        "The file changed again during the save. Another version was kept at {}.",
        path.display()
    ))
}

#[cfg(target_os = "linux")]
fn exchange(path: &Path, staged: &Path) -> io::Result<PathBuf> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, staged, CWD, path, RenameFlags::EXCHANGE)?;
    Ok(staged.to_owned())
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn exchange(path: &Path, staged: &Path) -> io::Result<PathBuf> {
    use std::os::windows::ffi::OsStrExt as _;
    use std::ptr::null;
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;

    let backup = path.with_file_name(format!(".previous-{}", uuid::Uuid::new_v4()));
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let (to, from, before) = (wide(path), wide(staged), wide(&backup));
    // SAFETY: all three paths are NUL-terminated and live through the call.
    let replaced = unsafe {
        ReplaceFileW(
            to.as_ptr(),
            from.as_ptr(),
            before.as_ptr(),
            0,
            null(),
            null(),
        )
    };
    if replaced == 0 {
        let error = io::Error::last_os_error();
        // Windows can move the original before failing to move the replacement.
        if backup.exists() {
            return Err(kept(&backup));
        }
        return Err(error);
    }
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    #[test]
    fn an_edit_between_the_check_and_replacement_is_put_back() -> io::Result<()> {
        let dir = tempfile::Builder::new()
            .prefix("workflow edits ")
            .tempdir()?;
        let path = dir.path().join("release.yaml");
        let mut file = tempfile::NamedTempFile::new_in(dir.path())?;
        file.write_all(b"mine")?;
        std::fs::write(&path, "outside edit")?;
        assert!(!checked(&path, file, "reviewed", "mine")?);
        assert_eq!(read(&path)?, "outside edit");
        assert_eq!(dir.path().read_dir()?.count(), 1);
        Ok(())
    }
}
