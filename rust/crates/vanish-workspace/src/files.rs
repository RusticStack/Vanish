//! Reading, describing and writing single files for a client.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use sha2::{Digest, Sha256};

use crate::blocking;
use crate::git::Git;
use crate::known::{self, KnownRoots, UnknownWorkspace};
use crate::media::{extension, header_mime_type};
use crate::paths::{self, ServerPaths};
use crate::root::{PathOutsideRoot, Resolved, resolve_within};
use crate::types::{FileContents, FileMetadata, MetadataKind};

/// How much of a file a client is sent.
pub const READ_MAX_BYTES: u64 = 1024 * 1024;
/// How much of a file a save compares against.
const COMPARE_MAX_BYTES: u64 = 8 * 1024 * 1024;
const MIME_HEADER_BYTES: u64 = 512;
const BOM: &str = "\u{feff}";

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error(
        "Workspace file operation '{operation}' failed at '{operation_path}' for resolved path '{resolved_path}' (requested as '{relative_path}' in '{cwd}')."
    )]
    Operation {
        operation: &'static str,
        operation_path: String,
        resolved_path: String,
        relative_path: String,
        cwd: String,
        #[source]
        source: io::Error,
    },
    #[error(
        "Workspace file '{relative_path}' resolves outside workspace root '{cwd}': {resolved_path}"
    )]
    ResolvedOutsideRoot {
        relative_path: String,
        cwd: String,
        resolved_path: String,
    },
    #[error("Workspace path '{relative_path}' in '{cwd}' is not a file: {resolved_path}")]
    NotFile {
        relative_path: String,
        cwd: String,
        resolved_path: String,
    },
    #[error(
        "Workspace file '{relative_path}' in '{cwd}' is binary and cannot be previewed as text."
    )]
    Binary {
        relative_path: String,
        cwd: String,
        resolved_path: String,
    },
    #[error(
        "Workspace file '{relative_path}' in '{cwd}' changed on disk and was not written: {resolved_path}"
    )]
    Changed {
        relative_path: String,
        cwd: String,
        resolved_path: String,
    },
    #[error(transparent)]
    OutsideRoot(#[from] PathOutsideRoot),
    #[error(transparent)]
    UnknownWorkspace(#[from] UnknownWorkspace),
}

impl FileError {
    /// The wire's name for what went wrong.
    #[must_use]
    pub fn failure(&self) -> &'static str {
        match self {
            Self::Operation { .. } | Self::UnknownWorkspace(_) => "operation_failed",
            Self::ResolvedOutsideRoot { .. } => "resolved_path_outside_root",
            Self::NotFile { .. } => "path_not_file",
            Self::Binary { .. } => "binary_file",
            Self::Changed { .. } => "changed_on_disk",
            Self::OutsideRoot(_) => "workspace_path_outside_root",
        }
    }
}

/// Length in UTF-16 units and SHA-256, as clients compute it for `ifRevisions`.
#[must_use]
pub fn content_revision(contents: &str) -> String {
    let digest = Sha256::digest(contents.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{}:{hex}", contents.encode_utf16().count())
}

/// A path under any `.git`, or one Windows or macOS would open as it.
fn is_git_metadata_name(segment: &str) -> bool {
    let name = segment.split(':').next().unwrap_or_default();
    let name = name.trim_end_matches(['.', ' ']).to_uppercase();
    name == ".GIT" || name == "GIT~1"
}

/// Whether writing `target` would change Git's own files, a bare repository's included.
fn is_in_git_folder(target: &str) -> io::Result<bool> {
    if target.split(['/', '\\']).any(is_git_metadata_name) {
        return Ok(true);
    }
    let mut folder = paths::parent(target);
    loop {
        let find = |name: &str| match fs::symlink_metadata(paths::join(&folder, name)) {
            Ok(info) => Ok(Some(info)),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        };
        if find("HEAD")?.is_some()
            && (find("commondir")?.is_some()
                || (find("objects")?.is_some() && find("refs")?.is_some()))
        {
            return Ok(true);
        }
        if find(".git")?.is_some_and(|info| info.is_file()) || paths::is_root(&folder) {
            return Ok(false);
        }
        folder = paths::parent(&folder);
    }
}

fn open_for_read(path: &str) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        // A FIFO with no writer must not hang the open.
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    options.open(path)
}

/// Opens the target itself: a link put there since it was resolved is not followed.
fn write_without_following(path: &str, contents: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = options.open(path)?;
    let info = file.metadata()?;
    if info.file_type().is_symlink() {
        return Err(io::Error::other("the target became a link"));
    }
    file.set_len(0)?;
    file.write_all(contents)
}

fn read_up_to(path: &str, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_for_read(path)?.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The text of `bytes`, or `None` for a binary file. A character cut by the read limit
/// is dropped, and so is a byte order mark.
fn decode(bytes: &[u8], truncated: bool) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if truncated && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    Some(text.strip_prefix(BOM).unwrap_or(text).to_owned())
}

/// What a request names, for the errors that describe it.
struct Request<'a> {
    cwd: &'a str,
    relative_path: &'a str,
    resolved: String,
}

impl Request<'_> {
    fn operation(
        &self,
        operation: &'static str,
        operation_path: &str,
        source: io::Error,
    ) -> FileError {
        FileError::Operation {
            operation,
            operation_path: operation_path.to_owned(),
            resolved_path: self.resolved.clone(),
            relative_path: self.relative_path.to_owned(),
            cwd: self.cwd.to_owned(),
            source,
        }
    }

    fn outside(&self, resolved_path: &str) -> FileError {
        FileError::ResolvedOutsideRoot {
            relative_path: self.relative_path.to_owned(),
            cwd: self.cwd.to_owned(),
            resolved_path: resolved_path.to_owned(),
        }
    }

    fn refused(&self) -> FileError {
        PathOutsideRoot {
            relative_path: self.relative_path.to_owned(),
        }
        .into()
    }
}

fn describe(server: &ServerPaths, requested: &str) -> Option<FileMetadata> {
    let path = paths::expand_home(&paths::to_host_path(requested), &server.home);
    if !paths::is_absolute(&path)
        || paths::is_network_path(&path)
        || paths::has_unsafe_name(path.get(2..).unwrap_or_default())
    {
        return None;
    }
    let info = fs::metadata(&path).ok()?;
    let real = paths::real_path(&path).ok()?;
    if server.is_internal(&real) {
        return None;
    }
    let (kind, byte_length) = if info.is_dir() {
        (MetadataKind::Directory, None)
    } else if info.is_file() {
        (MetadataKind::File, Some(info.len()))
    } else {
        (MetadataKind::Other, None)
    };
    let mime_type = (info.is_file() && info.len() > 0 && extension(&path).is_empty())
        .then(|| read_up_to(&real, MIME_HEADER_BYTES).ok())
        .flatten()
        .and_then(|header| header_mime_type(&header))
        .map(str::to_owned);
    Some(FileMetadata {
        kind,
        byte_length,
        mime_type,
    })
}

#[derive(Debug)]
pub struct Written {
    pub relative_path: String,
    /// A file that did not exist: listings and search need to see it.
    pub created: bool,
}

/// Every call on a client's path runs under a time limit (see `blocking`).
#[derive(Default)]
pub struct Files {
    server: Arc<ServerPaths>,
    writing: Arc<Writing>,
}

/// One lock per file being written.
type Writing = Mutex<HashMap<String, Arc<Mutex<()>>>>;

impl Files {
    #[must_use]
    pub fn new(server: ServerPaths) -> Self {
        Self {
            server: Arc::new(server),
            writing: Arc::default(),
        }
    }

    /// What each absolute path is; `None` where the client may not be told.
    #[must_use]
    pub fn metadata(&self, requested: &[String]) -> HashMap<String, Option<FileMetadata>> {
        // One call per volume, so that a hung one costs one wait and no other answer.
        let mut volumes: HashMap<String, Vec<String>> = HashMap::new();
        let mut found: HashMap<String, Option<FileMetadata>> = HashMap::new();
        for path in requested {
            if found.insert(path.clone(), None).is_none() {
                let host = paths::expand_home(path, &self.server.home);
                volumes
                    .entry(blocking::volume(&host))
                    .or_default()
                    .push(path.clone());
            }
        }
        for asked in volumes.into_values() {
            let server = Arc::clone(&self.server);
            let disk = paths::expand_home(&asked[0], &self.server.home);
            let described = blocking::run(&disk, move || {
                asked
                    .into_iter()
                    .filter_map(|path| Some((describe(&server, &path)?, path)))
                    .collect::<Vec<_>>()
            });
            for (metadata, path) in described.unwrap_or_default() {
                found.insert(path, Some(metadata));
            }
        }
        found
    }
    /// Reads a workspace-relative file, or any host file named absolutely.
    pub fn read(
        &self,
        cwd: &str,
        relative_path: &str,
        allow_missing: bool,
    ) -> Result<FileContents, FileError> {
        let disk = paths::resolve(cwd, &paths::expand_home(relative_path, &self.server.home));
        let server = Arc::clone(&self.server);
        let (root, path) = (cwd.to_owned(), relative_path.to_owned());
        blocking::run(&disk, move || {
            read_file(&server, &root, &path, allow_missing)
        })
        .unwrap_or_else(|source| Err(timed_out("read", cwd, relative_path, &disk, source)))
    }

    /// Writes a file inside a known workspace. With `if_revisions`, only when the file on
    /// disk still has one of those revisions or already holds `contents`.
    pub fn write(
        &self,
        roots: &KnownRoots,
        git: &Arc<dyn Git>,
        cwd: &str,
        relative_path: &str,
        contents: &str,
        if_revisions: Option<&[String]>,
    ) -> Result<Written, FileError> {
        let target = resolve_within(cwd, relative_path)?;
        let disk = target.absolute.clone();
        let (server, writing) = (Arc::clone(&self.server), Arc::clone(&self.writing));
        let (roots, git) = (roots.clone(), Arc::clone(git));
        let (root, path) = (cwd.to_owned(), relative_path.to_owned());
        let contents = contents.to_owned();
        let if_revisions = if_revisions.map(<[String]>::to_vec);
        blocking::run(&disk, move || {
            known::assert_contains(&roots, &*git, &root)?;
            let request = Request {
                cwd: &root,
                relative_path: &path,
                resolved: target.absolute.clone(),
            };
            write_file(
                &server,
                &writing,
                &request,
                &target,
                &contents,
                if_revisions.as_deref(),
            )
        })
        .unwrap_or_else(|source| Err(timed_out("write-file", cwd, relative_path, &disk, source)))
    }
}

fn timed_out(
    operation: &'static str,
    cwd: &str,
    relative_path: &str,
    path: &str,
    source: io::Error,
) -> FileError {
    FileError::Operation {
        operation,
        operation_path: path.to_owned(),
        resolved_path: path.to_owned(),
        relative_path: relative_path.to_owned(),
        cwd: cwd.to_owned(),
        source,
    }
}

fn write_file(
    server: &ServerPaths,
    writing: &Writing,
    request: &Request<'_>,
    target: &Resolved,
    contents: &str,
    if_revisions: Option<&[String]>,
) -> Result<Written, FileError> {
    let real = resolve_write_target(server, request, target)?;
    let key = if cfg!(windows) {
        real.to_lowercase()
    } else {
        real.clone()
    };
    let lock = Arc::clone(
        writing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key.clone())
            .or_default(),
    );
    let result = {
        let _writing = lock.lock().unwrap_or_else(PoisonError::into_inner);
        write_target(request, target, &real, contents, if_revisions)
    };
    let mut writing = writing.lock().unwrap_or_else(PoisonError::into_inner);
    // The map and this call hold the only two references when nobody else waits.
    if Arc::strong_count(&lock) == 2 {
        writing.remove(&key);
    }
    result
}

fn read_file(
    server: &ServerPaths,
    cwd: &str,
    relative_path: &str,
    allow_missing: bool,
) -> Result<FileContents, FileError> {
    let requested = if relative_path.starts_with("~/") || relative_path.starts_with("~\\") {
        paths::expand_home(relative_path, &server.home)
    } else {
        paths::to_host_path(relative_path)
    };
    let mut request = Request {
        cwd,
        relative_path,
        resolved: requested.clone(),
    };
    let absolute = paths::is_absolute(&requested);
    if paths::is_network_path(&requested) {
        // Only a network workspace may name a network file, and only one inside itself.
        let inside = paths::absolute(cwd).ok().is_some_and(|root| {
            paths::absolute(&requested)
                .ok()
                .is_some_and(|path| paths::is_within(&root, &path))
        });
        if !inside {
            return Err(request.refused());
        }
    }
    if !absolute {
        request.resolved = resolve_within(cwd, &requested)?.absolute;
    } else if paths::has_unsafe_name(requested.get(2..).unwrap_or_default())
        && !paths::is_network_path(&requested)
    {
        return Err(request.refused());
    }
    // A network path is collapsed first so `..` cannot walk it to another server.
    let lexical = if paths::is_network_path(&request.resolved) {
        paths::absolute(&request.resolved)
            .map_err(|e| request.operation("realpath-target", &request.resolved, e))?
    } else {
        request.resolved.clone()
    };
    let missing = || FileContents {
        relative_path: relative_path.to_owned(),
        contents: String::new(),
        byte_length: 0,
        truncated: false,
        exists: Some(false),
        read_only: None,
    };
    let (real, read_only) = match paths::real_path(&lexical) {
        Ok(real) => {
            let outside = !absolute && {
                let root = paths::absolute(cwd)
                    .and_then(|root| paths::real_path(&root))
                    .map_err(|e| request.operation("realpath-workspace-root", cwd, e))?;
                !paths::is_within_real(&root, &real)
            };
            // A link that leaves the workspace may not reach over the network.
            if outside && paths::is_network_path(&real) {
                return Err(request.outside(&real));
            }
            (real, outside)
        }
        Err(error) if allow_missing && error.kind() == io::ErrorKind::NotFound => {
            if !absolute {
                check_missing(&request, &lexical)?;
            }
            return Ok(missing());
        }
        Err(error) => return Err(request.operation("realpath-target", &lexical, error)),
    };
    if server.is_internal(&real) {
        return Err(request.refused());
    }
    let not_file = || FileError::NotFile {
        relative_path: relative_path.to_owned(),
        cwd: cwd.to_owned(),
        resolved_path: real.clone(),
    };
    let info = fs::metadata(&real).map_err(|e| request.operation("stat", &real, e))?;
    if !info.is_file() {
        return Err(not_file());
    }
    let file = open_for_read(&real).map_err(|e| request.operation("open", &real, e))?;
    let info = file
        .metadata()
        .map_err(|e| request.operation("stat", &real, e))?;
    if !info.is_file() {
        return Err(not_file());
    }
    let truncated = info.len() > READ_MAX_BYTES;
    let mut bytes = Vec::with_capacity(info.len().min(READ_MAX_BYTES) as usize);
    file.take(info.len().min(READ_MAX_BYTES))
        .read_to_end(&mut bytes)
        .map_err(|e| request.operation("read", &real, e))?;
    let contents = decode(&bytes, truncated).ok_or_else(|| FileError::Binary {
        relative_path: relative_path.to_owned(),
        cwd: cwd.to_owned(),
        resolved_path: real.clone(),
    })?;
    Ok(FileContents {
        relative_path: if absolute {
            relative_path.to_owned()
        } else {
            resolve_within(cwd, &requested)?.relative
        },
        contents,
        byte_length: if truncated {
            info.len()
        } else {
            bytes.len() as u64
        },
        truncated,
        exists: None,
        read_only: read_only.then_some(true),
    })
}

/// A missing file is only "missing" if no link above it dangles or leads off the host.
fn check_missing(request: &Request<'_>, path: &str) -> Result<(), FileError> {
    let mut current = path.to_owned();
    loop {
        current = paths::parent(&current);
        match paths::real_path(&current) {
            Ok(real) if paths::is_network_path(&real) => {
                let root = paths::absolute(request.cwd)
                    .and_then(|root| paths::real_path(&root))
                    .map_err(|e| request.operation("realpath-workspace-root", request.cwd, e))?;
                return if paths::is_within_real(&root, &real) {
                    Ok(())
                } else {
                    Err(request.outside(&real))
                };
            }
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if fs::symlink_metadata(&current).is_ok() || paths::is_root(&current) {
                    return Err(request.operation("realpath-target", &current, error));
                }
            }
            Err(error) => return Err(request.operation("realpath-target", &current, error)),
        }
    }
}

/// The real file a save of `target` would change, refused unless it stays inside the
/// workspace and outside Git's files.
fn resolve_write_target(
    server: &ServerPaths,
    request: &Request<'_>,
    target: &Resolved,
) -> Result<String, FileError> {
    let root = paths::absolute(request.cwd)
        .map_err(|e| request.operation("realpath-workspace-root", request.cwd, e))?;
    let real_root = paths::real_path(&root)
        .map_err(|e| request.operation("realpath-workspace-root", &root, e))?;
    let segments: Vec<&str> = target.relative.split('/').collect();
    let mut existing = segments.len();
    let real_target = loop {
        let prefix = segments[..existing]
            .iter()
            .fold(root.clone(), |path, name| paths::join(&path, name));
        match paths::real_path(&prefix) {
            Ok(real) => {
                break segments[existing..]
                    .iter()
                    .fold(real, |path, name| paths::join(&path, name));
            }
            Err(error) => {
                // Something there that cannot be resolved is a dangling link.
                if error.kind() != io::ErrorKind::NotFound
                    || fs::symlink_metadata(&prefix).is_ok()
                    || existing == 0
                {
                    return Err(request.operation("realpath-target", &prefix, error));
                }
                existing -= 1;
            }
        }
    };
    let named = segments
        .iter()
        .fold(real_root.clone(), |path, name| paths::join(&path, name));
    let in_git = |path: &str| {
        is_in_git_folder(path).map_err(|e| request.operation("realpath-target", path, e))
    };
    if !paths::is_within_real(&real_root, &real_target)
        || server.is_internal(&real_target)
        || in_git(&real_target)?
        || in_git(&named)?
    {
        return Err(request.outside(&real_target));
    }
    Ok(real_target)
}

fn write_target(
    request: &Request<'_>,
    target: &Resolved,
    real: &str,
    contents: &str,
    if_revisions: Option<&[String]>,
) -> Result<Written, FileError> {
    let changed = || FileError::Changed {
        relative_path: request.relative_path.to_owned(),
        cwd: request.cwd.to_owned(),
        resolved_path: real.to_owned(),
    };
    let existed = Path::new(real).exists();
    if let Some(accepted) = if_revisions {
        let bytes = match read_up_to(real, COMPARE_MAX_BYTES + 1) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(changed()),
            Err(error) => return Err(request.operation("read", real, error)),
        };
        if bytes.len() as u64 > COMPARE_MAX_BYTES {
            return Err(changed());
        }
        let current = content_revision(&decode(&bytes, false).ok_or_else(changed)?);
        if current != content_revision(contents) && !accepted.contains(&current) {
            return Err(changed());
        }
    }
    // A file saved with a byte order mark keeps it.
    let keeps_mark = !contents.starts_with(BOM)
        && existed
        && read_up_to(real, 3).is_ok_and(|head| head == BOM.as_bytes());
    let mut data = Vec::with_capacity(contents.len() + 3);
    if keeps_mark {
        data.extend_from_slice(BOM.as_bytes());
    }
    data.extend_from_slice(contents.as_bytes());
    let parent = paths::parent(real);
    fs::create_dir_all(&parent).map_err(|e| request.operation("make-directory", &parent, e))?;
    write_without_following(real, &data).map_err(|e| request.operation("write-file", real, e))?;
    Ok(Written {
        relative_path: target.relative.clone(),
        created: !existed,
    })
}
