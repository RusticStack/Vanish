//! Node.js and the worker as one file, for computers that get them over SSH and for packages that
//! are smaller with it. `worker/ship.mjs` makes it: a `tar` packed with Zstandard.

use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use ruzstd::decoding::StreamingDecoder;
use sha2::{Digest, Sha256};

/// Holds the SHA-256 of the file the folder came from, so that it is sent once.
pub const MARK: &str = ".archive-sha256";

struct Hashed<R> {
    inner: R,
    digest: Sha256,
}

impl<R: Read> Read for Hashed<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let length = self.inner.read(buffer)?;
        self.digest.update(&buffer[..length]);
        Ok(length)
    }
}

/// Removed unless it became the folder.
struct Unfinished(PathBuf);

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The archive beside `program` for this system, and a name that changes with it. Reading the
/// whole file for one would take a noticeable part of the server's start.
fn packed_beside(program: &Path) -> Option<(PathBuf, String)> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    let system = format!("{}-{arch}", std::env::consts::OS);
    let folder = program.parent()?;
    [folder.to_owned(), folder.join(system)]
        .into_iter()
        .find_map(|folder| {
            let archive = folder.join("claude.tar.zst");
            let file = std::fs::metadata(&archive)
                .ok()
                .filter(std::fs::Metadata::is_file)?;
            let made = file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            Some((archive, format!("{:x}-{:x}", file.len(), made.as_secs())))
        })
}

/// Where the archive beside `program` is unpacked, below the server's data. None without one.
pub(crate) fn unpacked(program: &Path, data: &Path) -> Option<PathBuf> {
    let (_, name) = packed_beside(program)?;
    Some(data.join("claude").join(name))
}

/// Fills a folder that [`unpacked`] named, unless it is there, and removes those of older
/// versions. Blocking.
pub(crate) fn unpack_once(program: &Path, folder: &Path) -> io::Result<()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let (Some((archive, name)), Some(all)) = (packed_beside(program), folder.parent()) else {
        return Ok(());
    };
    if folder.is_dir() || folder.file_name() != Some(name.as_ref()) {
        return Ok(());
    }
    std::fs::create_dir_all(all)?;
    for old in std::fs::read_dir(all)?.flatten() {
        let _ = std::fs::remove_dir_all(old.path());
    }
    place(std::fs::File::open(archive)?, None, folder)
}

/// Makes `folder` from the archive, in place of what is there. A worker that runs from the old
/// folder goes on.
///
/// # Errors
///
/// When the archive is not the one `sha256` names, or the folder cannot be written. What was
/// there stays then.
pub fn install(archive: impl Read, sha256: &str, folder: &Path) -> io::Result<()> {
    place(archive, Some(sha256), folder)
}

fn place(archive: impl Read, sha256: Option<&str>, folder: &Path) -> io::Result<()> {
    let beside = |what: &str| {
        let name = format!(".claude-{what}-{}", std::process::id());
        let path = folder.with_file_name(name);
        let _ = std::fs::remove_dir_all(&path);
        path
    };
    let new = Unfinished(beside("new"));
    std::fs::create_dir(&new.0)?;

    let mut source = BufReader::new(Hashed {
        inner: archive,
        digest: Sha256::new(),
    });
    let unpacked = unpack(&mut source, &new.0);
    // Also what follows the packed content counts, and the sender must not find the pipe closed.
    io::copy(&mut source, &mut io::sink())?;
    let digest = source.into_inner().digest.finalize();
    let actual: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    if sha256.is_some_and(|sha256| sha256 != actual) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The files for Claude do not match their checksum. Try again.",
        ));
    }
    unpacked?;
    std::fs::write(new.0.join(MARK), &actual)?;

    let old = Unfinished(beside("old"));
    match std::fs::rename(folder, &old.0) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    std::fs::rename(&new.0, folder)
}

fn unpack(source: impl Read, folder: &Path) -> io::Result<()> {
    let plain = StreamingDecoder::new(source).map_err(io::Error::other)?;
    let mut archive = tar::Archive::new(plain);
    archive.set_preserve_mtime(false);
    archive.unpack(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packed(content: &str) -> (Vec<u8>, String) {
        let mut tar = tar::Builder::new(Vec::new());
        for name in ["node", "node_modules/sdk/sdk.mjs"] {
            let mut header = tar::Header::new_ustar();
            header.set_size(content.len() as u64);
            header.set_mode(0o755);
            tar.append_data(&mut header, name, content.as_bytes())
                .unwrap();
        }
        let tar = tar.into_inner().unwrap();
        let level = ruzstd::encoding::CompressionLevel::Fastest;
        let packed = ruzstd::encoding::compress_to_vec(tar.as_slice(), level);
        let sha256 = Sha256::digest(&packed)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        (packed, sha256)
    }

    #[test]
    fn a_packed_worker_is_unpacked_once_for_each_version() {
        let home = tempfile::tempdir().unwrap();
        let (program, data) = (home.path().join("app/vanish"), home.path().join("data"));
        assert_eq!(unpacked(&program, &data), None);
        std::fs::create_dir(home.path().join("app")).unwrap();
        let put = |content| {
            std::fs::write(program.with_file_name("claude.tar.zst"), packed(content).0).unwrap();
            let folder = unpacked(&program, &data).unwrap();
            unpack_once(&program, &folder).unwrap();
            folder
        };
        let first = put("first");
        assert_eq!(std::fs::read(first.join("node")).unwrap(), b"first");
        std::fs::write(first.join("node"), "used").unwrap();
        unpack_once(&program, &first).unwrap();
        assert_eq!(std::fs::read(first.join("node")).unwrap(), b"used");
        let second = put("a longer second");
        assert_eq!(
            std::fs::read(second.join("node")).unwrap(),
            b"a longer second"
        );
        assert!(!first.exists());
    }

    #[test]
    fn replaces_the_folder_only_with_what_was_sent() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("claude");
        let sdk = folder.join("node_modules/sdk/sdk.mjs");
        let (first, first_sha) = packed("first");
        install(first.as_slice(), &first_sha, &folder).unwrap();
        assert_eq!(std::fs::read_to_string(&sdk).unwrap(), "first");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(folder.join("node"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o700, 0o700);
        }

        let (second, second_sha) = packed("second");
        for (archive, sha256) in [
            (&second[..], &first_sha),
            (&second[..second.len() / 2], &second_sha),
        ] {
            assert!(install(archive, sha256, &folder).is_err());
            assert_eq!(std::fs::read_to_string(&sdk).unwrap(), "first");
        }
        install(second.as_slice(), &second_sha, &folder).unwrap();
        assert_eq!(std::fs::read_to_string(&sdk).unwrap(), "second");
        assert_eq!(
            std::fs::read_to_string(folder.join(MARK)).unwrap(),
            second_sha
        );
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 1);
    }
}
