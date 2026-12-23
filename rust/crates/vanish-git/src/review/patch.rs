//! Reading git's numstat and patch output.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use sha2::{Digest, Sha256};

use super::types::{ChangeType, FileStat};
use crate::binary_format::is_binary_format;
use crate::exec::pattern;
use crate::text::{hex, utf16_floor, utf16_len};
use crate::unquote_git_path;

/// What `--raw` says about one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RawMeta {
    pub old_mode: String,
    pub new_mode: String,
    pub old_oid: String,
    pub new_oid: String,
    pub status: String,
}

#[derive(Debug, Default)]
pub(super) struct Numstat {
    pub files: Vec<FileStat>,
    pub raw: HashMap<String, RawMeta>,
    /// Paths numstat counts as binary.
    pub binary: HashSet<String>,
}

fn change_type(status: &str) -> ChangeType {
    match status.as_bytes().first() {
        Some(b'A') => ChangeType::New,
        Some(b'D') => ChangeType::Deleted,
        Some(b'R') if status == "R100" => ChangeType::RenamePure,
        Some(b'R') => ChangeType::RenameChanged,
        _ => ChangeType::Change,
    }
}

/// Parses `--numstat -z`, optionally preceded by `--raw` records.
pub(super) fn parse_numstat(stdout: &str) -> Numstat {
    let mut parsed = Numstat::default();
    let mut change_types = HashMap::new();
    let mut fields = stdout.split('\0');
    while let Some(field) = fields.next() {
        if let Some(record) = field.strip_prefix(':') {
            let parts: Vec<&str> = record.split(' ').collect();
            let status = parts.last().copied().unwrap_or("");
            if status.starts_with(['R', 'C']) {
                fields.next();
            }
            let Some(path) = fields.next() else {
                break;
            };
            change_types.insert(path, change_type(status));
            if let [old_mode, new_mode, old_oid, new_oid, _, ..] = parts.as_slice() {
                parsed.raw.insert(
                    path.to_owned(),
                    RawMeta {
                        old_mode: (*old_mode).to_owned(),
                        new_mode: (*new_mode).to_owned(),
                        old_oid: (*old_oid).to_owned(),
                        new_oid: (*new_oid).to_owned(),
                        status: status.to_owned(),
                    },
                );
            }
            continue;
        }
        let mut columns = field.splitn(3, '\t');
        let (Some(added), Some(removed), Some(name)) =
            (columns.next(), columns.next(), columns.next())
        else {
            continue;
        };
        let count = |text: &str| {
            text == "-" || (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        };
        if !count(added) || !count(removed) {
            continue;
        }
        let (previous_path, path) = if name.is_empty() {
            let (Some(previous), Some(path)) = (fields.next(), fields.next()) else {
                break;
            };
            (Some(previous), path)
        } else {
            (None, name)
        };
        // Symlinks and gitlinks hold paths and commit ids whatever their extension.
        let links_only = parsed.raw.get(path).is_some_and(|meta| {
            [&meta.old_mode, &meta.new_mode]
                .iter()
                .all(|mode| matches!(mode.as_str(), "120000" | "160000" | "000000"))
        });
        let binary = added == "-" || (!links_only && is_binary_format(path));
        if binary {
            parsed.binary.insert(path.to_owned());
        }
        let number = |text: &str| if binary { 0 } else { text.parse().unwrap_or(0) };
        parsed.files.push(FileStat {
            path: path.to_owned(),
            previous_path: previous_path.map(str::to_owned),
            change_type: change_types.get(path).copied(),
            additions: number(added),
            deletions: number(removed),
            fingerprint: None,
        });
    }
    parsed
}

/// The patch of each file. Git prints a type change, such as a file that became a symlink, as a
/// deletion and a creation under the same header line.
pub(super) fn split_patch(patch: &str) -> Vec<&str> {
    let mut sections: Vec<(usize, usize)> = Vec::new();
    let mut previous_header = None;
    let mut start = 0;
    while start < patch.len() {
        let end = patch[start..]
            .find("\ndiff --git ")
            .map_or(patch.len(), |at| start + at + 1);
        let section = &patch[start..end];
        // With its newline, so that a header cut by the output limit never equals the one before.
        let header = section.find('\n').map_or("", |at| &section[..=at]);
        match sections.last_mut() {
            Some(last) if previous_header == Some(header) => last.1 = end,
            _ => sections.push((start, end)),
        }
        previous_header = Some(header);
        start = end;
    }
    sections
        .into_iter()
        .map(|(start, end)| &patch[start..end])
        .collect()
}

/// Whether the header of a patch section names exactly this file.
pub(super) fn section_names_file(section: &str, file: &FileStat) -> bool {
    static RENAME: LazyLock<Option<Regex>> = LazyLock::new(|| {
        pattern(
            r"^.*\n(?:(?:old|new) mode \d+\n)*similarity index \d+%\nrename from (.*)\nrename to (.*)\n",
        )
    });
    let rename = RENAME.as_ref().and_then(|regex| regex.captures(section));
    if rename.is_some() || file.previous_path.is_some() {
        return rename.is_some_and(|names| {
            Some(unquote_git_path(&names[1])) == file.previous_path
                && unquote_git_path(&names[2]) == file.path
        });
    }
    let line = match section.find('\n') {
        Some(end) => &section[..end],
        None => section
            .char_indices()
            .next_back()
            .map_or("", |(at, _)| &section[..at]),
    };
    let Some(header) = line.get("diff --git ".len()..) else {
        return false;
    };
    // Without a rename the a/ and b/ names are equally long, even with spaces or C quoting.
    let middle = utf16_len(header) / 2;
    let at = utf16_floor(header, middle);
    utf16_len(&header[..at]) == middle
        && header[at..].starts_with(' ')
        && unquote_git_path(&header[..at]) == format!("a/{}", file.path)
        && unquote_git_path(&header[at + 1..]) == format!("b/{}", file.path)
}

/// The files `complete` adds to `tracked`; `None` when it also changed or dropped one.
pub(super) fn appended_files(tracked: &[FileStat], complete: &[FileStat]) -> Option<Vec<FileStat>> {
    let key = |file: &FileStat| {
        (
            file.path.clone(),
            file.previous_path.clone(),
            file.change_type.map(|kind| kind as u8),
            file.additions,
            file.deletions,
            file.fingerprint.clone(),
        )
    };
    let complete_keys: HashSet<_> = complete.iter().map(key).collect();
    let tracked_keys: HashSet<_> = tracked.iter().map(key).collect();
    if !tracked_keys.is_subset(&complete_keys) {
        return None;
    }
    let added: Vec<FileStat> = complete
        .iter()
        .filter(|file| !tracked_keys.contains(&key(file)))
        .cloned()
        .collect();
    (added.len() + tracked.len() == complete.len()).then_some(added)
}

/// The identity of a diff and its file list.
pub(super) fn diff_hash(diff: &str, files: &[FileStat]) -> serde_json::Result<String> {
    Ok(hex(&Sha256::digest(serde_json::to_vec(&(diff, files))?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_change_is_one_section() {
        let patch = "diff --git a/x b/x\ndeleted file mode 100644\ndiff --git a/x b/x\nnew file mode 120000\ndiff --git a/y b/y\n";
        assert_eq!(split_patch(patch).len(), 2);
    }

    #[test]
    fn headers_name_files_with_spaces() {
        let file = FileStat {
            path: "a b".into(),
            previous_path: None,
            change_type: None,
            additions: 0,
            deletions: 0,
            fingerprint: None,
        };
        assert!(section_names_file("diff --git a/a b b/a b\n", &file));
        assert!(!section_names_file("diff --git a/a b/a\n", &file));
    }
}
