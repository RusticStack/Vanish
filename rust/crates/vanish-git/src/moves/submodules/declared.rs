//! What `.gitmodules` declares, read so that no name, path or address in it can reach outside the
//! checkout or be taken for an option.

use std::collections::BTreeMap;
use std::path::Path;

use url::Url;

use super::refused;
use crate::moves::error::MoveError;
use crate::moves::run::{Run, command};
use crate::paths;

/// One submodule of `.gitmodules`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::moves) struct Declaration {
    pub(super) name: String,
    /// As written, or why the submodule cannot be used.
    url: Result<String, String>,
    pub(super) update_none: bool,
}

/// The declarations by checkout path.
pub(in crate::moves) type Declarations = BTreeMap<String, Declaration>;

impl Declaration {
    pub(super) fn url(&self) -> Result<&str, MoveError> {
        self.url.as_deref().map_err(refused)
    }
}

/// The submodules the `.gitmodules` of `revision` declares.
pub(in crate::moves) async fn read_gitmodules(
    run: Run<'_>,
    repository: &Path,
    revision: &str,
) -> Result<Declarations, MoveError> {
    let unusable = |detail: &str| MoveError::refused("config", detail);
    let entry = command(
        repository,
        [
            "ls-tree",
            "-z",
            "--full-tree",
            revision,
            "--",
            ".gitmodules",
        ],
    )
    .fail_on_output_limit();
    let entry = run.run(entry).await?.stdout;
    if entry.is_empty() {
        return Ok(Declarations::new());
    }
    if !entry.starts_with("100644 blob ") && !entry.starts_with("100755 blob ") {
        return Err(unusable(".gitmodules must be a regular file."));
    }
    let listing = command(
        repository,
        [
            "config",
            "--null",
            "--blob",
            &format!("{revision}:.gitmodules"),
            "--get-regexp",
            r"^submodule\..*\.(path|url|update)$",
        ],
    )
    .allow_failure()
    .fail_on_output_limit();
    let listed = run.run(listing).await?;
    // Exit 1 means no key matches.
    if listed.exit_code == 1 && listed.stdout.is_empty() {
        return Ok(Declarations::new());
    }
    if listed.exit_code != 0 {
        return Err(unusable("Could not read .gitmodules."));
    }
    parse(&listed.stdout).map_err(|detail| unusable(&detail))
}

/// Reads `submodule.<name>.<field>\n<value>` records separated by NUL.
fn parse(listing: &str) -> Result<Declarations, String> {
    #[derive(Default)]
    struct Section<'a> {
        name: &'a str,
        path: Option<&'a str>,
        url: Option<&'a str>,
        update: Option<&'a str>,
    }
    let mut sections: Vec<Section<'_>> = Vec::new();
    for (key, value) in listing
        .split('\0')
        .filter_map(|record| record.split_once('\n'))
    {
        let Some((name, field)) = key
            .strip_prefix("submodule.")
            .and_then(|rest| rest.rsplit_once('.'))
            .filter(|(name, _)| !name.is_empty())
        else {
            continue;
        };
        let at = match sections.iter().position(|section| section.name == name) {
            Some(at) => at,
            None => {
                sections.push(Section {
                    name,
                    ..Section::default()
                });
                sections.len() - 1
            }
        };
        match field {
            "path" => sections[at].path = Some(value),
            "url" => sections[at].url = Some(value),
            "update" => sections[at].update = Some(value),
            _ => {}
        }
    }
    let mut declarations = Declarations::new();
    for section in sections {
        let Some(path) = section.path else {
            continue;
        };
        let Some(path) = normalized_path(path) else {
            return Err(format!(
                "Submodule {} has an invalid path in .gitmodules.",
                section.name
            ));
        };
        let url = if declarations.contains_key(&path) {
            Err(format!(
                "Submodule {path} is declared more than once in .gitmodules."
            ))
        } else if !is_safe_name(section.name) {
            Err(format!(
                "Submodule {path} has an invalid name in .gitmodules."
            ))
        } else {
            section
                .url
                .filter(|url| is_safe_url(url))
                .map(str::to_owned)
                .ok_or_else(|| format!("Submodule {path} in .gitmodules is missing a valid URL."))
        };
        let declaration = Declaration {
            name: section.name.to_owned(),
            update_none: url.is_ok() && section.update == Some("none"),
            url,
        };
        declarations.insert(path, declaration);
    }
    Ok(declarations)
}

fn has_control_characters(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_control())
}

/// Windows ignores dots and spaces at the end of a name.
fn is_git_directory(segment: &str) -> bool {
    segment
        .trim_end_matches(['.', ' '])
        .eq_ignore_ascii_case(".git")
}

fn normalized_path(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.starts_with('/') || raw.contains('\\') || has_control_characters(raw) {
        return None;
    }
    let segments: Vec<&str> = raw
        .split('/')
        .filter(|segment| !matches!(*segment, "" | "."))
        .collect();
    let is_unsafe = segments
        .iter()
        .any(|segment| *segment == ".." || is_git_directory(segment));
    (!segments.is_empty() && !is_unsafe).then(|| segments.join("/"))
}

/// The name becomes a path below `modules/` in the git directory.
fn is_safe_name(name: &str) -> bool {
    !has_control_characters(name)
        && !name.contains('\\')
        && !name
            .split('/')
            .any(|segment| matches!(segment, "" | "." | "..") || is_git_directory(segment))
}

pub(super) fn is_safe_url(url: &str) -> bool {
    !url.is_empty() && !url.starts_with('-') && !has_control_characters(url)
}

/// The address to clone from. A relative one starts at `base`, the address of the repository
/// that declares it, which itself may be a path from `repository`.
pub(super) fn resolve_url(
    base: Option<&str>,
    raw: &str,
    display: &str,
    repository: Option<&Path>,
) -> Result<String, MoveError> {
    if !raw.starts_with("./") && !raw.starts_with("../") {
        return if is_safe_url(raw) {
            Ok(raw.to_owned())
        } else {
            Err(invalid_url(display))
        };
    }
    let Some(base) = base else {
        return Err(refused(format!(
            "Submodule {display} uses a relative URL, but this repository has no remote configured."
        )));
    };
    join_url(base, raw, repository)
        .filter(|url| is_safe_url(url))
        .ok_or_else(|| invalid_url(display))
}

fn invalid_url(display: &str) -> MoveError {
    refused(format!("Submodule {display} has an invalid URL."))
}

fn join_url(base: &str, relative: &str, repository: Option<&Path>) -> Option<String> {
    if has_scheme(base) {
        let slash = if base.ends_with('/') { "" } else { "/" };
        let base = Url::parse(&format!("{base}{slash}")).ok()?;
        return base.join(relative).ok().map(String::from);
    }
    if let Some((host, path)) = scp_address(base) {
        let is_absolute = path.starts_with('/');
        let mut segments: Vec<&str> = path
            .split('/')
            .filter(|segment| !matches!(*segment, "" | "."))
            .collect();
        for segment in relative.split('/') {
            match segment {
                "" | "." => {}
                ".." => {
                    if segments.pop().is_none() && !is_absolute {
                        return None;
                    }
                }
                segment => segments.push(segment),
            }
        }
        let path = segments.join("/");
        return match (is_absolute, path.is_empty()) {
            (true, _) => Some(format!("{host}:/{path}")),
            (false, true) => None,
            (false, false) => Some(format!("{host}:{path}")),
        };
    }
    let base = repository.map_or_else(|| base.into(), |root| paths::resolve(root, base));
    Some(
        paths::resolve(base, relative)
            .to_string_lossy()
            .into_owned(),
    )
}

fn has_scheme(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    })
}

/// `user@host` and the path of an address like `user@host:path`; not a Windows drive.
fn scp_address(address: &str) -> Option<(&str, &str)> {
    let (host, path) = address.split_once(':')?;
    let is_drive = host.len() == 1
        && host.starts_with(|c: char| c.is_ascii_alphabetic())
        && path.starts_with(['/', '\\']);
    (!host.is_empty() && !host.contains(['/', '\\']) && !is_drive).then_some((host, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn records(fields: &[(&str, &str)]) -> String {
        fields
            .iter()
            .map(|(key, value)| format!("submodule.{key}\n{value}\0"))
            .collect()
    }

    #[test]
    fn keeps_paths_and_names_inside_the_checkout() {
        assert_eq!(normalized_path("./a//b/"), Some("a/b".to_owned()));
        assert_eq!(normalized_path("..vendor"), Some("..vendor".to_owned()));
        for path in [
            "",
            ".",
            "/a",
            "a\\b",
            "../a",
            "a/../b",
            "a/.GIT",
            ".git. ./x",
            "a\nb",
        ] {
            assert_eq!(normalized_path(path), None, "{path:?}");
        }
        for name in [
            "", "/a", "a/", "a//b", "a/../b", "a/.git", "a\\b", "a\u{7f}",
        ] {
            assert!(!is_safe_name(name), "{name:?}");
        }
        assert!(is_safe_name("deps/objects"));
    }

    #[test]
    fn reads_declarations_and_says_what_is_wrong_with_one() {
        let read = parse(&records(&[
            ("a.b.path", "one"),
            ("a.b.url", "https://host/one"),
            ("a.b.update", "none"),
            ("two.path", "two"),
            ("two.url", "-uoption"),
            ("three.path", "one"),
            ("three.url", "https://host/three"),
            ("../four.path", "four"),
            ("../four.url", "https://host/four"),
            ("unplaced.url", "https://host/five"),
        ]))
        .unwrap();
        let message = |path: &str| read[path].url().unwrap_err().to_string();
        assert_eq!(read.len(), 3);
        assert_eq!(
            message("one"),
            "Submodule one is declared more than once in .gitmodules."
        );
        assert_eq!(
            message("two"),
            "Submodule two in .gitmodules is missing a valid URL."
        );
        assert_eq!(
            message("four"),
            "Submodule four has an invalid name in .gitmodules."
        );
        let once = parse(&records(&[
            ("a.b.path", "one"),
            ("a.b.url", "https://host/one"),
            ("a.b.update", "none"),
        ]))
        .unwrap();
        assert_eq!(once["one"].name, "a.b");
        assert!(once["one"].update_none);
        assert_eq!(once["one"].url().unwrap(), "https://host/one");
        assert_eq!(
            parse(&records(&[("bad.path", "../out")])),
            Err("Submodule bad has an invalid path in .gitmodules.".to_owned())
        );
    }

    #[test]
    fn resolves_relative_addresses_as_git_does() {
        let resolve = |base, raw| resolve_url(Some(base), raw, "sub", None).ok();
        for (base, raw, expected) in [
            (
                "https://host/a/b.git",
                "../c.git",
                Some("https://host/a/c.git"),
            ),
            (
                "https://host/a/b.git/",
                "./c.git",
                Some("https://host/a/b.git/c.git"),
            ),
            (
                "ssh://git@host:22/a/b",
                "../../c",
                Some("ssh://git@host:22/c"),
            ),
            ("git@host:a/b.git", "../c.git", Some("git@host:a/c.git")),
            ("git@host:/a/b.git", "../../../c", Some("git@host:/c")),
            ("git@host:b", "../../c", None),
            ("git@host:b", "../", None),
            ("https://host/a", "https://other/x", Some("https://other/x")),
            ("https://host/a", "--upload-pack=x", None),
        ] {
            assert_eq!(resolve(base, raw).as_deref(), expected, "{base} {raw}");
        }
        let error = resolve_url(None, "../c", "deps/c", None).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Submodule deps/c uses a relative URL, but this repository has no remote configured."
        );
        let root = std::env::temp_dir().join("repo");
        let local = resolve_url(Some("../origin.git"), "../c.git", "c", Some(&root)).unwrap();
        assert_eq!(Path::new(&local), std::env::temp_dir().join("c.git"));
    }
}
