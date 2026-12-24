//! Paths of a server's files. The server may run on another system than this client, so the path
//! itself says how it is written.

/// `C:/a`, `/a` or `\\\\server\\share`.
#[must_use]
pub fn is_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with(['/', '\\'])
        || (bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
}

pub(super) fn is_windows(path: &str) -> bool {
    path.contains('\\') || path.as_bytes().get(1) == Some(&b':')
}

/// The whole path of a file of `folder`, written as the folder is.
#[must_use]
pub fn within(folder: &str, path: &str) -> String {
    if is_absolute(path) || path.is_empty() {
        return if path.is_empty() { folder } else { path }.to_owned();
    }
    let folder = folder.trim_end_matches(['/', '\\']);
    if folder.contains('\\') {
        format!("{folder}\\{}", path.replace('/', "\\"))
    } else {
        format!("{folder}/{path}")
    }
}

/// `path` as seen from `folder`, with `/`. `None` when it lies outside. An empty path is the folder.
#[must_use]
pub fn inside(folder: &str, path: &str) -> Option<String> {
    let plain = |path: &str| path.replace('\\', "/");
    if !is_absolute(path) {
        let mut parts: Vec<String> = Vec::new();
        for part in plain(path).split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                part => parts.push(part.to_owned()),
            }
        }
        return Some(parts.join("/"));
    }
    let (root, path) = (plain(folder), plain(path));
    let root = root.trim_end_matches('/');
    let start = path.get(..root.len())?;
    let same = if is_windows(folder) {
        start.eq_ignore_ascii_case(root)
    } else {
        start == root
    };
    let rest = &path[root.len()..];
    (same && (rest.is_empty() || rest.starts_with('/'))).then(|| rest.trim_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_seen_from_its_folder() {
        for (folder, path, seen) in [
            ("C:\\work\\app", "c:/work/app/src/a.ts", Some("src/a.ts")),
            ("/work/app", "/work/app", Some("")),
            ("/work/app", "/work/apple/a.ts", None),
            ("/work/app", "/Work/app/a.ts", None),
            ("/work/app", "./src//a.ts", Some("src/a.ts")),
            ("/work/app", "src/../b.ts", Some("b.ts")),
            ("/work/app", "../b.ts", None),
        ] {
            assert_eq!(inside(folder, path).as_deref(), seen, "{path}");
        }
        assert_eq!(within("C:\\work\\", "src/a.ts"), "C:\\work\\src\\a.ts");
        assert_eq!(within("/work", "/etc/hosts"), "/etc/hosts");
        assert_eq!(within("/work", ""), "/work");
    }
}
