//! The hosts of the user's SSH config and `known_hosts` (`packages/ssh/src/config.ts`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use crate::target::{DiscoveredHost, HostSource, SshTarget};

/// Includes nested deeper than this are not followed; `ssh` itself stops at 16.
const MAX_INCLUDE_DEPTH: usize = 32;

#[derive(Debug, thiserror::Error)]
#[error("Failed to discover SSH hosts.")]
pub struct DiscoveryError {
    pub path: PathBuf,
    #[source]
    pub source: io::Error,
}

/// The folder whose `.ssh` holds the user's config.
#[must_use]
pub fn default_home() -> Option<PathBuf> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .find_map(|name| std::env::var_os(name).filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

/// The hosts named in `<home>/.ssh/config`, with its includes, and those only `known_hosts` has.
///
/// # Errors
/// If a file that is there cannot be read.
pub fn discover_hosts(home: &Path) -> Result<Vec<DiscoveredHost>, DiscoveryError> {
    let directory = home.join(".ssh");
    let mut config = Config {
        home,
        visited: HashSet::new(),
        aliases: Vec::new(),
        rules: Vec::new(),
    };
    config.read(&directory.join("config"), &[], 0)?;
    let known = match std::fs::read(directory.join("known_hosts")) {
        Ok(bytes) => parse_known_hosts(&String::from_utf8_lossy(&bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        Err(source) => {
            return Err(DiscoveryError {
                path: directory.join("known_hosts"),
                source,
            });
        }
    };

    let mut found: BTreeMap<String, DiscoveredHost> = BTreeMap::new();
    let mut names = HashSet::new();
    let mut destinations = HashSet::new();
    for alias in &config.aliases {
        let hostname = configured_hostname(alias, &config.rules);
        let port = configured_port(alias, &config.rules);
        for name in [Some(alias.as_str()), hostname.as_deref()]
            .into_iter()
            .flatten()
        {
            names.insert(name.to_lowercase());
            destinations.insert((name.to_lowercase(), port.clone()));
        }
        found.insert(
            alias.clone(),
            host(
                alias,
                hostname.as_deref().unwrap_or(alias),
                None,
                HostSource::SshConfig,
            ),
        );
    }
    for (hostname, port) in known {
        let name = hostname.to_lowercase();
        // A port-less entry connects as `ssh <host>`, so a matching alias's Port applies to it.
        let covered = match port {
            None => names.contains(&name),
            Some(port) => {
                destinations.contains(&(name.clone(), Some(port.to_string())))
                    || destinations.contains(&(name, None))
            }
        };
        if covered {
            continue;
        }
        let key = format!(
            "{hostname}\0{}",
            port.map(|port| port.to_string()).unwrap_or_default()
        );
        found.insert(
            key,
            host(&hostname, &hostname, port, HostSource::KnownHosts),
        );
    }

    let mut hosts: Vec<DiscoveredHost> = found.into_values().collect();
    hosts.sort_by(|left, right| collate(&left.target.alias, &right.target.alias));
    Ok(hosts)
}

fn host(alias: &str, hostname: &str, port: Option<u16>, source: HostSource) -> DiscoveredHost {
    DiscoveredHost {
        target: SshTarget {
            alias: alias.to_owned(),
            hostname: hostname.to_owned(),
            username: None,
            port,
            wsl: false,
        },
        source,
    }
}

/// The patterns of an enclosing `Host` block; `None` when it cannot be told (`Match`, bad quoting).
type Condition = Option<Vec<String>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Directive {
    HostName,
    Port,
}

struct Rule {
    conditions: Vec<Condition>,
    /// `None`: an include that cannot be read, which may set anything.
    directive: Option<Directive>,
    value: Option<String>,
}

struct Config<'a> {
    home: &'a Path,
    visited: HashSet<PathBuf>,
    aliases: Vec<String>,
    rules: Vec<Rule>,
}

impl Config<'_> {
    fn unknown(&mut self, conditions: Vec<Condition>) {
        self.rules.push(Rule {
            conditions,
            directive: None,
            value: None,
        });
    }

    fn read(
        &mut self,
        file: &Path,
        inherited: &[Condition],
        depth: usize,
    ) -> Result<(), DiscoveryError> {
        let path = normalize(file);
        if self.visited.contains(&path) || depth > MAX_INCLUDE_DEPTH {
            // Read each file once, but never reuse its rules under a different include.
            self.unknown(inherited.to_vec());
            return Ok(());
        }
        let failed = |source| DiscoveryError {
            path: path.clone(),
            source,
        };
        match std::fs::metadata(&path) {
            Ok(found) if found.is_dir() => return Ok(()),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(failed(error)),
        }
        self.visited.insert(path.clone());

        let bytes = std::fs::read(&path).map_err(failed)?;
        let mut condition: Condition = Some(vec!["*".to_owned()]);
        for line in String::from_utf8_lossy(&bytes).split('\n') {
            let Some((directive, args)) = parse_line(line) else {
                continue;
            };
            let conditions = || {
                let mut all = inherited.to_vec();
                all.push(condition.clone());
                all
            };
            let single = args.as_deref().and_then(|args| match args {
                [value] => Some(value.clone()),
                _ => None,
            });
            match directive.as_str() {
                "host" => {
                    for alias in args.iter().flatten() {
                        if !alias.is_empty() && !is_pattern(alias) && !self.aliases.contains(alias)
                        {
                            self.aliases.push(alias.clone());
                        }
                    }
                    condition = args;
                }
                "match" => condition = None,
                "hostname" => self.rules.push(Rule {
                    conditions: conditions(),
                    directive: Some(Directive::HostName),
                    value: single,
                }),
                "port" => self.rules.push(Rule {
                    conditions: conditions(),
                    directive: Some(Directive::Port),
                    value: single
                        .and_then(|value| value.parse::<u16>().ok())
                        .filter(|port| *port > 0)
                        .map(|port| port.to_string()),
                }),
                "include" => {
                    let conditions = conditions();
                    let Some(patterns) = args else {
                        self.unknown(conditions);
                        continue;
                    };
                    for pattern in patterns {
                        let home_relative = after_tilde(&pattern);
                        if pattern.contains('%')
                            || pattern.contains("${")
                            || pattern.contains('[')
                            || (pattern.starts_with('~') && home_relative.is_none())
                        {
                            self.unknown(conditions.clone());
                            continue;
                        }
                        let expanded = match home_relative {
                            Some(rest) => self.home.join(rest),
                            None => self.home.join(".ssh").join(&pattern),
                        };
                        for included in expand_glob(&normalize(&expanded))? {
                            self.read(&included, &conditions, depth + 1)?;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// The rest of a `~` or `~/...` path.
fn after_tilde(pattern: &str) -> Option<&str> {
    let rest = pattern.strip_prefix('~')?;
    if rest.is_empty() {
        return Some(rest);
    }
    rest.strip_prefix(['/', '\\'])
}

/// `path.resolve`: `.` and `..` removed without looking at the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// One config line as OpenSSH splits it: the keyword, an optional `=`, then the arguments with
/// quotes, the escapes `\\` `\"` `\'` and `\ `, and `#` starting a comment. No arguments for bad
/// quoting.
fn parse_line(line: &str) -> Option<(String, Option<Vec<String>>)> {
    let line = line.trim_end_matches([' ', '\t', '\r', '\x0c']);
    let line = line.trim_start_matches([' ', '\t', '\r']);
    let end = line.find([' ', '\t', '\r', '=']).unwrap_or(line.len());
    let (keyword, rest) = line.split_at(end);
    if keyword.is_empty() {
        return None;
    }
    let rest = rest.trim_start_matches([' ', '\t', '\r']);
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    let rest = rest.trim_start_matches([' ', '\t', '\r']);

    let mut args = Vec::new();
    let mut token: Option<String> = None;
    let mut quote: Option<char> = None;
    let mut chars = rest.chars().peekable();
    while let Some(char) = chars.next() {
        let escaped = char == '\\'
            && chars.peek().is_some_and(|&next| {
                matches!(next, '"' | '\'' | '\\') || (quote.is_none() && next == ' ')
            });
        if escaped {
            token.get_or_insert_default().extend(chars.next());
        } else if let Some(open) = quote {
            if char == open {
                quote = None;
            } else {
                token.get_or_insert_default().push(char);
            }
        } else if char == '"' || char == '\'' {
            quote = Some(char);
            token.get_or_insert_default();
        } else if char == ' ' || char == '\t' {
            args.extend(token.take());
        } else if char == '#' && token.is_none() {
            break;
        } else {
            token.get_or_insert_default().push(char);
        }
    }
    args.extend(token);
    Some((keyword.to_lowercase(), quote.is_none().then_some(args)))
}

fn has_wildcard(value: &str) -> bool {
    value.contains(['*', '?'])
}

fn is_pattern(value: &str) -> bool {
    has_wildcard(value) || value.starts_with('!')
}

/// OpenSSH matches on UTF-8 bytes, so `?` takes one byte.
fn wildcard_match(pattern: &[u8], value: &[u8]) -> bool {
    let (mut p, mut v) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while v < value.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, v));
                p += 1;
            }
            Some(&wanted) if wanted == b'?' || wanted == value[v] => {
                p += 1;
                v += 1;
            }
            _ => {
                let Some((at, from)) = star else {
                    return false;
                };
                star = Some((at, from + 1));
                p = at + 1;
                v = from + 1;
            }
        }
    }
    pattern[p..].iter().all(|&byte| byte == b'*')
}

/// The files an include pattern names, in OpenSSH's order.
fn expand_glob(pattern: &Path) -> Result<Vec<PathBuf>, DiscoveryError> {
    let text = pattern.to_string_lossy();
    // The `?` of a `\\?\` prefix is not a wildcard.
    if !has_wildcard(text.strip_prefix(r"\\?\").unwrap_or(&text)) {
        return Ok(vec![pattern.to_path_buf()]);
    }
    let (Some(parent), Some(name)) = (pattern.parent(), pattern.file_name()) else {
        return Ok(Vec::new());
    };
    let name = name.to_string_lossy().into_owned();
    let parent_is_glob = has_wildcard(&parent.to_string_lossy());

    let mut matched = Vec::new();
    for directory in expand_glob(parent)? {
        let entries = match directory_entries(&directory) {
            Ok(entries) => entries,
            // Like OpenSSH's glob, a directory that cannot be read matches nothing.
            Err(error) if parent_is_glob || missing_or_unreadable(&error) => continue,
            Err(source) => {
                return Err(DiscoveryError {
                    path: directory,
                    source,
                });
            }
        };
        for entry in entries {
            let entry_name = entry.to_string_lossy();
            if entry_name.starts_with('.') && !name.starts_with('.') {
                continue;
            }
            if wildcard_match(name.as_bytes(), entry_name.as_bytes()) {
                matched.push(directory.join(&entry));
            }
        }
    }
    matched.sort_by(|left, right| {
        left.as_os_str()
            .as_encoded_bytes()
            .cmp(right.as_os_str().as_encoded_bytes())
    });
    Ok(matched)
}

fn directory_entries(directory: &Path) -> io::Result<Vec<OsString>> {
    if !std::fs::metadata(directory)?.is_dir() {
        return Ok(Vec::new());
    }
    std::fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect()
}

fn missing_or_unreadable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::PermissionDenied | ErrorKind::NotADirectory
    ) || error.raw_os_error() == Some(ELOOP)
}

const ELOOP: i32 = if cfg!(windows) { 1921 } else { 40 };

fn matches_host(alias: &str, patterns: &[String]) -> bool {
    let mut matched = false;
    for pattern in patterns {
        let (negated, pattern) = match pattern.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, pattern.as_str()),
        };
        let matches = if is_pattern(pattern) {
            wildcard_match(pattern.as_bytes(), alias.as_bytes())
        } else {
            pattern == alias
        };
        if !matches {
            continue;
        }
        if negated {
            return false;
        }
        matched = true;
    }
    matched
}

enum Configured<'a> {
    Unset,
    Unsure,
    Value(&'a str),
}

fn configured<'a>(alias: &str, directive: Directive, rules: &'a [Rule]) -> Configured<'a> {
    for rule in rules {
        if rule.directive.is_some_and(|own| own != directive)
            || rule
                .conditions
                .iter()
                .flatten()
                .any(|patterns| !matches_host(alias, patterns))
        {
            continue;
        }
        // SSH takes the first value; an uncertain earlier value blocks later ones.
        return match &rule.value {
            Some(value) if rule.conditions.iter().all(Option::is_some) => Configured::Value(value),
            _ => Configured::Unsure,
        };
    }
    Configured::Unset
}

fn configured_hostname(alias: &str, rules: &[Rule]) -> Option<String> {
    let Configured::Value(value) = configured(alias, Directive::HostName, rules) else {
        return None;
    };
    let other_token = value
        .match_indices('%')
        .any(|(at, _)| !value[at + 1..].starts_with('h'));
    (!other_token && !value.contains('$')).then(|| value.replace("%h", alias))
}

/// `None` when the port is uncertain, so the alias still covers every `known_hosts` port.
fn configured_port(alias: &str, rules: &[Rule]) -> Option<String> {
    match configured(alias, Directive::Port, rules) {
        Configured::Unset => Some("22".to_owned()),
        Configured::Value(port) => Some(port.to_owned()),
        Configured::Unsure => None,
    }
}

fn parse_known_host(raw: &str) -> Option<(String, Option<u16>)> {
    if let Some(rest) = raw.strip_prefix('[')
        && let Some((name, port)) = rest.split_once("]:")
        && !name.is_empty()
        && !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
    {
        let port = port.parse::<u16>().ok().filter(|port| *port > 0)?;
        return Some((name.to_owned(), Some(port)));
    }
    // One colon is `host:port` of an old entry; several are an IPv6 address.
    let name = match (raw.find(':'), raw.rfind(':')) {
        (Some(first), Some(last)) if first == last => &raw[..last],
        _ => raw,
    };
    Some((name.to_owned(), None))
}

fn parse_known_hosts(raw: &str) -> Vec<(String, Option<u16>)> {
    let mut hosts = BTreeMap::new();
    for line in raw.split('\n') {
        let mut line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("@cert-authority")
            && rest.starts_with(char::is_whitespace)
        {
            line = rest.trim_start();
        }
        let field = line.split_whitespace().next().unwrap_or_default();
        if field.is_empty() || field.starts_with(['|', '@']) {
            continue;
        }
        for raw_host in field.split(',') {
            let Some((name, port)) = parse_known_host(raw_host.trim()) else {
                continue;
            };
            let name = name.trim();
            if name.is_empty() || is_pattern(name) {
                continue;
            }
            hosts.insert((name.to_owned(), port), ());
        }
    }
    let mut hosts: Vec<_> = hosts.into_keys().collect();
    hosts.sort_by(|left, right| collate(&left.0, &right.0).then(left.1.cmp(&right.1)));
    hosts
}

/// `localeCompare` for host names: punctuation, then digits, then letters; case only breaks ties,
/// lower case first. Other scripts compare by code point.
fn collate(left: &str, right: &str) -> Ordering {
    const PUNCTUATION: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    fn primary(char: char) -> u32 {
        match PUNCTUATION.find(char) {
            Some(rank) => u32::try_from(rank).unwrap_or_default(),
            None => 0x100 + u32::from(char.to_lowercase().next().unwrap_or(char)),
        }
    }
    left.chars()
        .map(primary)
        .cmp(right.chars().map(primary))
        .then_with(|| {
            left.chars()
                .map(char::is_uppercase)
                .cmp(right.chars().map(char::is_uppercase))
        })
        .then_with(|| left.cmp(right))
}
