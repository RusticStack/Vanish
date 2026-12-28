//! Adding a project: reading what was typed as a folder of a server, and as a repository.
//!
//! The server may run on another system than this app, so nothing here asks the own system how
//! paths look: a path says it itself.

use std::fmt;

use vanish_contracts::FilesystemBrowseEntry;
use vanish_contracts::pull::{PullPage, parse_number, repository_url};

/// Where a path starts and how its parts are joined.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Path {
    /// `/`, `~/`, `C:\`, or `\\server\share\`.
    root: String,
    separator: char,
    parts: Vec<String>,
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.root)?;
        for (index, part) in self.parts.iter().enumerate() {
            if index > 0 {
                write!(f, "{}", self.separator)?;
            }
            f.write_str(part)?;
        }
        Ok(())
    }
}

fn is_windows(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with("\\\\")
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

fn read(path: &str) -> Option<Path> {
    let path = path.trim();
    let split = |rest: &str, separator: char| -> Vec<String> {
        rest.split(|c| c == separator || (separator == '\\' && c == '/'))
            .filter(|part| !part.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    };
    if let Some(rest) = path.strip_prefix("\\\\") {
        let mut parts = split(rest, '\\');
        if parts.len() < 2 {
            return None;
        }
        let rest = parts.split_off(2);
        return Some(Path {
            root: format!("\\\\{}\\{}\\", parts[0], parts[1]),
            separator: '\\',
            parts: rest,
        });
    }
    if is_windows(path) {
        return Some(Path {
            root: format!("{}\\", &path[..2]),
            separator: '\\',
            parts: split(&path[2..], '\\'),
        });
    }
    let (root, rest) = if path == "~" {
        ("~/", "")
    } else if let Some(rest) = path.strip_prefix("~/") {
        ("~/", rest)
    } else {
        ("/", path.strip_prefix('/')?)
    };
    Some(Path {
        root: root.to_owned(),
        separator: '/',
        parts: split(rest, '/'),
    })
}

/// The folder a typed path names, without `.` and `..`. Fails with the text to show.
pub fn folder(typed: &str, server_runs_windows: bool) -> Result<String, String> {
    if is_windows(typed.trim()) && !server_runs_windows {
        return Err("This server does not run Windows. Its paths start with /.".to_owned());
    }
    let mut path = read(typed).ok_or("Type the whole path of the folder.")?;
    let mut parts: Vec<String> = Vec::new();
    for part in std::mem::take(&mut path.parts) {
        match part.as_str() {
            "." => {}
            ".." => {
                // The server knows what is above its home folder.
                let above_home = parts.last().is_none_or(|last| last == "..");
                if path.root == "~/" && above_home {
                    parts.push(part);
                } else {
                    parts.pop();
                }
            }
            _ => parts.push(part),
        }
    }
    path.parts = parts;
    Ok(path.to_string())
}

/// A typed path as the folder to list and the beginning of a name in it.
#[must_use]
pub fn split(typed: &str) -> (String, &str) {
    let typed = typed.trim();
    if typed == "~" {
        return ("~/".to_owned(), "");
    }
    if is_windows(typed) && typed.len() == 2 {
        return (format!("{typed}\\"), "");
    }
    let cut = typed
        .rfind(|c| c == '/' || (c == '\\' && is_windows(typed)))
        .map_or(0, |at| at + 1);
    (typed[..cut].to_owned(), &typed[cut..])
}

/// The folder above, ending in a separator; none at the top.
#[must_use]
pub fn up(folder: &str) -> Option<String> {
    let mut path = read(folder)?;
    path.parts.pop()?;
    let above = path.to_string();
    Some(if above.ends_with(path.separator) {
        above
    } else {
        format!("{above}{}", path.separator)
    })
}

#[must_use]
pub fn inside(folder: &str, name: &str) -> String {
    let separator = if is_windows(folder) { '\\' } else { '/' };
    let folder = folder.trim();
    if folder.ends_with(separator) || folder.ends_with('/') {
        format!("{folder}{name}")
    } else {
        format!("{folder}{separator}{name}")
    }
}

/// The name of a project in this folder.
#[must_use]
pub fn title(folder: &str) -> String {
    let last = read(folder).and_then(|mut path| {
        let root = path.root.trim_end_matches(path.separator).to_owned();
        path.parts
            .pop()
            .or_else(|| root.rsplit(path.separator).next().map(ToOwned::to_owned))
    });
    last.filter(|name| !name.is_empty())
        .unwrap_or_else(|| folder.trim().to_owned())
}

/// Whether two paths name one folder: Windows does not tell upper from lower case.
#[must_use]
pub fn same(one: &str, other: &str) -> bool {
    let normal = |path: &str| {
        let text = read(path).map_or_else(|| path.trim().to_owned(), |path| path.to_string());
        if is_windows(&text) {
            text.to_lowercase()
        } else {
            text
        }
    };
    normal(one) == normal(other)
}

/// Where typing starts: where the server keeps projects, else its home folder.
#[must_use]
pub fn start(base: &str) -> String {
    let base = base.trim();
    if base.is_empty() {
        return "~/".to_owned();
    }
    // A bare name is a folder in the home folder.
    let base = read(base).map_or_else(|| format!("~/{base}"), |path| path.to_string());
    if base.ends_with(['/', '\\']) {
        base
    } else {
        inside(&base, "")
    }
}

/// The folder of a project below the root of its repository, with `/` between the names. None when
/// the project is the whole repository.
#[must_use]
pub fn below(root: &str, folder: &str) -> Option<String> {
    let (root, mut folder) = (read(root)?, read(folder)?);
    let names = folder
        .parts
        .split_off(root.parts.len().min(folder.parts.len()));
    let is_below = !names.is_empty() && same(&root.to_string(), &folder.to_string());
    is_below.then(|| names.join("/"))
}

/// The folders whose name begins with, or else contains, what was typed. Those that begin with a
/// dot show when a dot was typed.
#[must_use]
pub fn matching<'a>(
    folders: &'a [FilesystemBrowseEntry],
    typed: &str,
) -> Vec<&'a FilesystemBrowseEntry> {
    let typed = typed.to_lowercase();
    let mut found: Vec<(bool, &FilesystemBrowseEntry)> = folders
        .iter()
        .filter(|folder| typed.starts_with('.') || !folder.name.starts_with('.'))
        .filter_map(|folder| {
            let name = folder.name.to_lowercase();
            let at = name.find(&typed)?;
            Some((at > 0, folder))
        })
        .collect();
    found.sort_by_key(|(later, _)| *later);
    found.into_iter().map(|(_, folder)| folder).collect()
}

/// What to clone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    /// The address Git clones from.
    pub address: String,
    /// The name of its folder.
    pub name: String,
}

/// Reads `owner/name` of GitHub, the address of a page of a repository there, or any address Git
/// understands. Fails with the text to show.
pub fn repository(typed: &str) -> Result<Repository, String> {
    let typed = typed.trim();
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    let on_github = |path: &str| {
        let mut parts = path.split('/').filter(|part| !part.is_empty());
        let owner = parts.next().filter(|part| plain(part))?;
        let name = parts.next()?.trim_end_matches(".git");
        plain(name).then(|| Repository {
            address: format!("https://github.com/{owner}/{name}.git"),
            name: name.to_owned(),
        })
    };
    let page = ["https://github.com/", "http://github.com/", "github.com/"]
        .iter()
        .find_map(|site| typed.strip_prefix(site))
        .map(|rest| rest.split(['?', '#']).next().unwrap_or(rest));
    if let Some(page) = page {
        return on_github(page).ok_or_else(|| "Add the name of the repository.".to_owned());
    }
    // A Git helper can run a command. An IPv6 literal in an HTTP(S) URL also contains "::".
    if typed.starts_with('-')
        || (typed.contains("::") && repository_url(typed).is_none())
        || typed.contains(char::is_whitespace)
    {
        return Err("Enter an https or ssh address, or owner/name on GitHub.".to_owned());
    }
    let is_address = typed.contains("://") || typed.contains(':') || typed.starts_with(['/', '~']);
    if !is_address {
        let short = typed.split('/').count() == 2;
        return on_github(typed)
            .filter(|_| short)
            .ok_or_else(|| "Type the address of the repository, or owner/name on GitHub.".into());
    }
    let name = typed
        .trim_end_matches(['/', '\\'])
        .trim_end_matches(".git")
        .rsplit(['/', ':', '\\'])
        .next()
        .unwrap_or_default();
    if name.is_empty() {
        return Err("Add the name of the repository.".to_owned());
    }
    Ok(Repository {
        address: typed.to_owned(),
        name: name.to_owned(),
    })
}

/// The address of a repository that a folder was cloned from, for a clone on another computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    /// Without a login.
    pub address: String,
    /// Its addresses over SSH and HTTPS, if it is on GitHub.
    pub ways: Option<[String; 2]>,
}

/// Reads the address in the settings of a repository.
#[must_use]
pub fn remote(address: &str) -> Remote {
    let address = address.trim();
    let web = ["https://", "http://"]
        .iter()
        .find_map(|scheme| Some((scheme, address.strip_prefix(scheme)?)));
    let address = web.map_or_else(
        || address.to_owned(),
        |(scheme, rest)| {
            let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            let host = host.rsplit('@').next().unwrap_or(host);
            format!("{scheme}{host}{path}")
        },
    );
    let on_github = [
        "https://github.com/",
        "http://github.com/",
        "ssh://git@github.com/",
        "ssh://git@github.com:22/",
        "git@github.com:",
    ];
    let path = on_github.iter().find_map(|site| {
        let path = address.strip_prefix(site)?.trim_matches('/');
        (!path.is_empty()).then_some(path)
    });
    let ways = path.map(|path| {
        [
            format!("git@github.com:{path}"),
            format!("https://github.com/{path}"),
        ]
    });
    Remote { address, ways }
}

/// The most a file can hold that goes along to another computer: a server sends no more of one.
const FILE_LIMIT: u64 = 1024 * 1024;

/// How large a file is, or that it is too large to go along to another computer.
///
/// # Errors
/// The text to show for a file that is too large.
pub fn file_size(bytes: u64) -> Result<String, String> {
    if bytes > FILE_LIMIT {
        return Err("Over 1 MB".to_owned());
    }
    Ok(crate::panel::machine::bytes(bytes))
}

/// Whether a file that Git ignores is wanted on nearly every other computer: the variables a
/// program is started with.
#[must_use]
pub fn is_wanted_elsewhere(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let more = name.strip_prefix(".env.");
    matches!(name, ".env" | ".envrc" | ".dev.vars") || more.is_some_and(|rest| !rest.is_empty())
}

/// The folders ghq clones an address into, such as `github.com`, `acme`, `harbor`. None for a
/// folder on the computer, and when a name in it cannot be a folder everywhere.
#[must_use]
pub fn by_host(address: &str) -> Option<Vec<String>> {
    let address = address.trim();
    if is_windows(address) {
        return None;
    }
    let (host, path) = match address.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_once('/')?;
            // Git sends the `#` of an ssh address as part of the path.
            let end: &[char] = match scheme {
                "ssh" => &['?'],
                "http" | "https" => &['?', '#'],
                _ => return None,
            };
            let path = path.split(end).next()?;
            let path = percent_encoding::percent_decode_str(path).decode_utf8();
            (host, path.ok()?.into_owned())
        }
        None => {
            let (host, path) = address.split_once(':')?;
            (host, path.split('?').next()?.to_owned())
        }
    };
    let host = host.rsplit('@').next()?;
    if host.starts_with('[') {
        return None;
    }
    // A port is not part of the folder's name.
    let host = host.split(':').next()?;
    let mut folders: Vec<String> = std::iter::once(host)
        .chain(path.split('/').filter(|name| !name.is_empty()))
        .map(ToOwned::to_owned)
        .collect();
    let last = folders.last_mut()?;
    if let Some(name) = last.strip_suffix(".git") {
        *last = name.to_owned();
    }
    (folders.len() > 1 && folders.iter().all(|name| is_folder_name(name))).then_some(folders)
}

/// Whether every system takes it as the name of a folder.
fn is_folder_name(name: &str) -> bool {
    let kept = |c: char| "\\/:*?\"<>|".contains(c) || c.is_control();
    let device = name.split('.').next().unwrap_or(name).trim_end();
    let device = device.to_ascii_lowercase();
    let numbered = device
        .strip_prefix("com")
        .or_else(|| device.strip_prefix("lpt"))
        .is_some_and(|rest| {
            let mut rest = rest.chars();
            let digit = |c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³');
            rest.next().is_some_and(digit) && rest.next().is_none()
        });
    let reserved = ["con", "prn", "aux", "nul", "conin$", "conout$"].contains(&device.as_str());
    // This also refuses `.` and `..`.
    !name.is_empty()
        && !name.ends_with([' ', '.'])
        && !name.contains(kept)
        && !reserved
        && !numbered
}

/// The pull request in what was typed or pasted: a number, its page, or the command
/// that checks it out. A number comes without its `#`.
#[must_use]
pub fn pull_request(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let named = typed
        .strip_prefix("gh pr checkout ")
        .or_else(|| typed.strip_prefix("gt pr checkout "))
        .map_or(typed, |rest| {
            rest.split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_matches(['"', '\''])
        });
    let number = named.strip_prefix('#').unwrap_or(named);
    if number.len() <= 9 && parse_number(number).is_some() {
        return Some(number.to_owned());
    }
    let page = PullPage::parse(named)?;
    let github = named.starts_with("https://") && page.host == "github.com";
    (page.number <= 999_999_999 && (github || page.is_gitea())).then_some(page.url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_path_is_read_as_its_server_writes_it() {
        assert_eq!(
            folder(" C:/work/../code/app\\ ", true).as_deref(),
            Ok("C:\\code\\app")
        );
        assert_eq!(folder("//srv//./api/", false).as_deref(), Ok("/srv/api"));
        assert_eq!(folder("~/../shared", false).as_deref(), Ok("~/../shared"));
        assert_eq!(
            folder("\\\\nas\\code\\app", true).as_deref(),
            Ok("\\\\nas\\code\\app")
        );
        assert!(folder("C:\\work", false).is_err());
        assert!(folder("work/app", true).is_err());
    }

    #[test]
    fn typing_lists_the_folder_and_narrows_by_the_last_name() {
        assert_eq!(split("C:\\work\\va"), ("C:\\work\\".to_owned(), "va"));
        assert_eq!(split("D:"), ("D:\\".to_owned(), ""));
        assert_eq!(split("~/code/"), ("~/code/".to_owned(), ""));
        // On Linux a backslash belongs to the name.
        assert_eq!(split("/srv/a\\b"), ("/srv/".to_owned(), "a\\b"));
        assert_eq!(up("C:\\work\\"), Some("C:\\".to_owned()));
        assert_eq!(up("/srv/api"), Some("/srv/".to_owned()));
        assert_eq!(up("C:\\"), None);
        assert_eq!(up("~/"), None);
    }

    #[test]
    fn a_project_is_found_and_named_by_its_folder() {
        assert!(same("c:\\Work\\App\\", "C:/work/app"));
        assert!(!same("/srv/App", "/srv/app"));
        assert_eq!(title("C:\\work\\app\\"), "app");
        assert_eq!(title("\\\\nas\\code"), "code");
        assert_eq!(start(""), "~/");
        assert_eq!(start("code"), "~/code/");
        assert_eq!(start("D:\\code"), "D:\\code\\");
        assert_eq!(inside("D:\\code\\", "app"), "D:\\code\\app");
    }

    #[test]
    fn a_project_goes_to_another_computer_by_the_address_of_its_repository() {
        let github = Some([
            "git@github.com:acme/harbor.git".to_owned(),
            "https://github.com/acme/harbor.git".to_owned(),
        ]);
        for address in [
            "https://me:key@github.com/acme/harbor.git",
            "ssh://git@github.com:22/acme/harbor.git",
            "git@github.com:acme/harbor.git",
        ] {
            let remote = remote(address);
            assert_eq!(remote.ways, github, "{address}");
            assert!(!remote.address.contains("key"));
        }
        // Another host may serve one of the two only.
        let own = remote("https://me@git.acme.dev/harbor");
        assert_eq!(own.address, "https://git.acme.dev/harbor");
        assert_eq!(own.ways, None);

        let part = Some("apps/web".to_owned());
        assert_eq!(below("C:/work/harbor", "c:\\work\\harbor\\apps\\web"), part);
        assert_eq!(below("/srv/harbor/", "/srv/harbor"), None);
        assert_eq!(below("/srv/harbor", "/srv/harbor-api/web"), None);
        assert_eq!(below("/srv/harbor", "/srv"), None);

        assert!(is_wanted_elsewhere("apps/web/.env.local"));
        assert!(!is_wanted_elsewhere("notes/.environment"));
        assert!(file_size(FILE_LIMIT).is_ok());
        assert!(file_size(FILE_LIMIT + 1).is_err());
    }

    #[test]
    fn a_clone_can_go_into_folders_of_its_host_and_owner() {
        let folders = |address| by_host(address).map(|folders| folders.join("/"));
        let harbor = Some("github.com/acme/harbor".to_owned());
        assert_eq!(folders("https://github.com/acme/harbor.git"), harbor);
        assert_eq!(folders("git@github.com:acme/harbor.git"), harbor);
        assert_eq!(folders("ssh://git@github.com:22/acme/harbor/"), harbor);
        assert_eq!(
            folders("https://me:key@github.com/acme/harbor?tab=readme"),
            harbor
        );
        assert_eq!(
            folders("https://host.dev/a%20b/c"),
            Some("host.dev/a b/c".to_owned())
        );
        for unsafe_or_local in [
            "C:\\code\\harbor",
            "/srv/harbor",
            "https://github.com/../harbor",
            "https://github.com/acme/%2e%2e%2fharbor",
            "https://github.com/acme/con.git",
            "https://github.com",
        ] {
            assert_eq!(folders(unsafe_or_local), None, "{unsafe_or_local}");
        }
    }

    #[test]
    fn a_pull_request_is_a_number_a_page_or_a_checkout_command() {
        let page = Some("https://github.com/acme/harbor/pull/42".to_owned());
        assert_eq!(pull_request(" #42 "), Some("42".to_owned()));
        assert_eq!(
            pull_request("gh pr checkout 42 --force"),
            Some("42".to_owned())
        );
        assert_eq!(
            pull_request("https://github.com/acme/harbor/pull/42/files#r1"),
            page
        );
        assert_eq!(
            pull_request("https://github.com/acme/harbor/issues/42"),
            None
        );
        assert_eq!(pull_request("0"), None);
        assert_eq!(pull_request("my-branch"), None);
    }

    #[test]
    fn checkout_can_name_a_gitea_instance_but_does_not_expand_github_hosts() {
        assert_eq!(
            pull_request("gt pr checkout 42 --force").as_deref(),
            Some("42")
        );
        let page = "https://forge.test:8443/Team/Acme/Harbor/pulls/42";
        assert_eq!(
            pull_request(&format!("gt pr checkout '{page}/files#comment'")).as_deref(),
            Some(page)
        );
        assert_eq!(
            pull_request("https://github.com.other.test/o/r/pull/42"),
            None
        );
        assert_eq!(
            pull_request("gt pr checkout https://me@forge.test/o/r/pulls/42"),
            None
        );
        assert_eq!(pull_request("gt pr checkout 00042"), None);
    }

    #[test]
    fn a_forge_url_reaches_the_server_with_its_port_path_and_protocol_intact() {
        for address in [
            "https://git.example:3080/Code/Acme/Kit",
            "http://[::1]:3080/Code/Acme/Kit.git",
            "git@ssh.example:Acme/Kit.git",
            "ssh://git@ssh.example:2202/Acme/Kit.git",
        ] {
            let repo = repository(address).unwrap();
            assert_eq!(repo.address, address);
            assert_eq!(repo.name, "Kit");
        }
        assert_eq!(by_host("http://[::1]:3080/Code/Acme/Kit.git"), None);
        assert!(repository("ext::https://git.example/o/r").is_err());
    }

    #[test]
    fn a_repository_is_an_address_or_a_name_on_github() {
        let read = |typed: &str| repository(typed).map(|found| (found.address, found.name));
        let vanish = Ok((
            "https://github.com/acme/harbor.git".to_owned(),
            "harbor".to_owned(),
        ));
        assert_eq!(read("acme/harbor"), vanish);
        assert_eq!(read("https://github.com/acme/harbor/pull/7?w=1"), vanish);
        assert_eq!(
            read("git@github.com:acme/harbor.git"),
            Ok((
                "git@github.com:acme/harbor.git".to_owned(),
                "harbor".to_owned()
            ))
        );
        assert!(read("acme/").is_err());
        assert!(read("harbor").is_err());
        assert!(read("ext::sh -c id").is_err());
        assert!(read("--upload-pack=x").is_err());
        assert!(read("https://github.com/acme").is_err());
    }
}
