//! Path arithmetic for paths that come from clients. Lexical rules follow Node's
//! `path.resolve`; anything that decides access is checked again on the real path.

use std::io;
use std::path::{Path, PathBuf};

/// The identity of a file or directory on its volume. A replacement at the same path
/// must not inherit the previous occupant's permissions.
pub fn file_identity(path: &Path) -> io::Result<String> {
    Ok(match file_id::get_file_id(path)? {
        file_id::FileId::Inode {
            device_id,
            inode_number,
        } => format!("{device_id}:{inode_number}"),
        file_id::FileId::LowRes {
            volume_serial_number,
            file_index,
        } => {
            format!("{volume_serial_number}:{file_index}")
        }
        file_id::FileId::HighRes {
            volume_serial_number,
            file_id,
        } => {
            format!("{volume_serial_number}:{file_id}")
        }
    })
}

const SEPARATOR: char = if cfg!(windows) { '\\' } else { '/' };

fn is_separator(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

fn starts_with_two_separators(path: &str) -> bool {
    let mut chars = path.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some('\\' | '/'), Some('\\' | '/'))
    )
}

/// A path that could reach another machine. Such a path is never opened or statted
/// unless it lies inside the workspace that asked for it.
#[must_use]
pub fn is_network_path(path: &str) -> bool {
    // `\??\UNC\host` is the NT spelling of a UNC path and starts with one separator.
    starts_with_two_separators(path)
        || (cfg!(windows) && (path.starts_with(r"\??\") || path.starts_with("/??/")))
}

#[must_use]
pub fn is_absolute(path: &str) -> bool {
    if cfg!(windows) {
        let bytes = path.as_bytes();
        path.starts_with(['/', '\\'])
            || (bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'/' | b'\\'))
    } else {
        path.starts_with('/')
    }
}

fn drive_of(path: &str) -> Option<char> {
    let bytes = path.as_bytes();
    (cfg!(windows) && bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| char::from(bytes[0]))
}

/// Splits an absolute path into its root (ending in a separator) and the rest.
fn split_root(path: &str) -> (String, &str) {
    if !cfg!(windows) {
        return ("/".to_owned(), path.trim_start_matches('/'));
    }
    if let Some(drive) = drive_of(path) {
        return (
            format!("{drive}:\\"),
            path[2..].trim_start_matches(is_separator),
        );
    }
    if starts_with_two_separators(path) {
        let rest = path.trim_start_matches(is_separator);
        let mut parts = rest.splitn(3, is_separator);
        let server = parts.next().unwrap_or_default();
        let share = parts.next().unwrap_or_default();
        let tail = parts.next().unwrap_or_default();
        return if share.is_empty() {
            (format!("\\\\{server}\\"), tail)
        } else {
            (format!("\\\\{server}\\{share}\\"), tail)
        };
    }
    ("\\".to_owned(), path.trim_start_matches(is_separator))
}

fn assemble(root: &str, parts: &[&str]) -> String {
    let mut out = root.to_owned();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push(SEPARATOR);
        }
        out.push_str(part);
    }
    out
}

/// `path.resolve(base, path)`: `base` must be absolute. `.` and `..` collapse on the
/// names as written, before any link is followed.
#[must_use]
pub fn resolve(base: &str, path: &str) -> String {
    let (root, rest, base_rest) = if let Some(drive) = drive_of(path) {
        if is_absolute(path) {
            let (root, rest) = split_root(path);
            (root, rest.to_owned(), None)
        } else {
            // `C:name` is relative to the base on the same drive, else to the drive root.
            let (base_root, base_rest) = split_root(base);
            let same = drive_of(&base_root).is_some_and(|d| d.eq_ignore_ascii_case(&drive));
            let root = if same {
                base_root
            } else {
                format!("{drive}:\\")
            };
            (
                root,
                path[2..].to_owned(),
                same.then(|| base_rest.to_owned()),
            )
        }
    } else if is_absolute(path) {
        if cfg!(windows) && !starts_with_two_separators(path) {
            let (base_root, _) = split_root(base);
            (
                base_root,
                path.trim_start_matches(is_separator).to_owned(),
                None,
            )
        } else {
            let (root, rest) = split_root(path);
            (root, rest.to_owned(), None)
        }
    } else {
        let (root, base_rest) = split_root(base);
        (root, path.to_owned(), Some(base_rest.to_owned()))
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in base_rest
        .iter()
        .flat_map(|b| b.split(is_separator))
        .chain(rest.split(is_separator))
    {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    assemble(&root, &parts)
}

/// `path.resolve(path)`, against the process folder when `path` is relative.
pub fn absolute(path: &str) -> io::Result<String> {
    if is_absolute(path) {
        return Ok(resolve("/", path));
    }
    Ok(resolve(&text(&std::env::current_dir()?), path))
}

#[must_use]
pub fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[must_use]
pub fn join(base: &str, name: &str) -> String {
    resolve(base, name)
}

#[must_use]
pub fn parent(path: &str) -> String {
    let (root, rest) = split_root(path);
    let mut parts: Vec<&str> = rest.split(is_separator).filter(|p| !p.is_empty()).collect();
    parts.pop();
    assemble(&root, &parts)
}

#[must_use]
pub fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches(is_separator);
    trimmed.rsplit(is_separator).next().unwrap_or(trimmed)
}

#[must_use]
pub fn is_root(path: &str) -> bool {
    split_root(path).1.is_empty()
}

fn components(path: &str) -> Vec<&str> {
    let plain = path
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| path.strip_prefix(r"\\?\"))
        .filter(|_| cfg!(windows))
        .unwrap_or(path);
    plain
        .split(is_separator)
        .filter(|p| !p.is_empty())
        .collect()
}

fn remainder(root: &str, path: &str, same: fn(&str, &str) -> bool) -> Option<String> {
    if starts_with_two_separators(root) != starts_with_two_separators(path)
        && !path.starts_with(r"\\?\")
        && !root.starts_with(r"\\?\")
    {
        return None;
    }
    let root = components(root);
    let path = components(path);
    (path.len() >= root.len() && root.iter().zip(&path).all(|(a, b)| same(a, b)))
        .then(|| path[root.len()..].join("/"))
}

fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a == b || a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

/// `path` below `root` with `/` separators, `""` for the root itself, compared the
/// way the platform compares names that have not been resolved.
#[must_use]
pub fn relative_within(root: &str, path: &str) -> Option<String> {
    remainder(root, path, same_name)
}

#[must_use]
pub fn is_within(root: &str, path: &str) -> bool {
    relative_within(root, path).is_some()
}

/// Containment of two real paths. Both carry the names as stored on disk, so they are
/// compared exactly: a case-sensitive folder on Windows can hold `a` beside `A`.
#[must_use]
pub fn is_within_real(root: &str, path: &str) -> bool {
    remainder(root, path, |a, b| a == b).is_some()
}

/// The path with every link, junction and short name resolved.
pub fn real_path(path: &str) -> io::Result<String> {
    Ok(text(&dunce::canonicalize(PathBuf::from(path))?))
}

#[must_use]
pub fn expand_home(path: &str, home: &str) -> String {
    if path == "~" {
        return home.to_owned();
    }
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => join(home, rest),
        None => path.to_owned(),
    }
}

#[must_use]
pub fn is_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes.get(2), None | Some(b'/' | b'\\'))
}

/// Maps a drive path written for the other side of a Windows host to this host's
/// form: Git Bash's `/c/x` on Windows, `C:\x` through `wslpath` on Linux.
#[cfg(windows)]
#[must_use]
pub fn to_host_path(path: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.len() >= 2
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && matches!(bytes.get(2), None | Some(b'/'))
    {
        let drive = char::from(bytes[1]).to_ascii_uppercase();
        return format!("{drive}:/{}", path.get(3..).unwrap_or_default());
    }
    path.to_owned()
}

#[cfg(not(windows))]
#[must_use]
pub fn to_host_path(path: &str) -> String {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    if !is_windows_drive_path(path) || path.contains('\0') {
        return path.to_owned();
    }
    let translated = Command::new("wslpath")
        .args(["-u", path])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()
        .and_then(|mut child| {
            let deadline = Instant::now() + Duration::from_secs(1);
            while child.try_wait().ok()?.is_none() {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            child.wait_with_output().ok()
        })
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default();
    let linux = translated.strip_suffix('\n').unwrap_or(&translated);
    if linux.starts_with('/') {
        linux.to_owned()
    } else {
        path.to_owned()
    }
}

/// A name Windows would not store as written: a stream (`a:b`), a drive, a device,
/// or one that trailing dots and spaces reduce to nothing or to `..`.
#[must_use]
pub fn is_unsafe_name(name: &str) -> bool {
    if !cfg!(windows) || name.is_empty() || name == "." || name == ".." {
        return false;
    }
    if name.contains(':') || name.trim_end_matches(['.', ' ']).is_empty() {
        return true;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    let stem = stem.to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() >= 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && matches!(
            &stem[3..],
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        ))
}

#[must_use]
pub fn has_unsafe_name(relative: &str) -> bool {
    relative.split(is_separator).any(is_unsafe_name)
}

/// Where the server keeps its own state. No client may read or sign a path in here.
#[derive(Debug, Clone, Default)]
pub struct ServerPaths {
    pub home: String,
    pub state_dir: String,
    pub secrets_dir: String,
}

impl ServerPaths {
    /// Takes a real path. The server's secrets and its databases are internal.
    #[must_use]
    pub fn is_internal(&self, real: &str) -> bool {
        let resolved = |dir: &str| real_path(dir).unwrap_or_else(|_| dir.to_owned());
        if !self.secrets_dir.is_empty() && is_within(&resolved(&self.secrets_dir), real) {
            return true;
        }
        #[cfg(unix)]
        if real.starts_with("/dev/fd/") || real.starts_with("/proc/") {
            return true;
        }
        !self.state_dir.is_empty()
            && relative_within(&resolved(&self.state_dir), real)
                .is_some_and(|rest| !rest.contains('/') && rest.to_lowercase().contains(".sqlite"))
    }
}
