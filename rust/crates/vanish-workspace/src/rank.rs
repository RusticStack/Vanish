//! Fuzzy ranking of names. The query grammar is fff's own parser, the matcher its own, and the
//! bonuses follow the scoring of fff 0.11.0: changed files and files of the last commits are
//! boosted, ties go to the newest. Opened files are not recorded, so there is no frecency to add.

use fff_query_parser::{
    Constraint, DirSearchConfig, FFFQuery, FileSearchConfig, FuzzyQuery, GitStatusFilter,
    ParserConfig,
};
use neo_frizbee::{Config, Match, Matcher, Scoring, SortStrategy};

use crate::gitfacts::{self, Facts};
use crate::index::{Item, View};
use crate::media::is_project_icon_path;
use crate::types::{Entries, EntryKind, ProjectEntry};

const FILENAME_FALLBACK_MAX: usize = 15_000;

struct Scored<'a> {
    item: &'a Item,
    total: i64,
}

fn extension_matches(name: &str, extension: &str) -> bool {
    let (name, extension) = (name.as_bytes(), extension.as_bytes());
    name.len() > extension.len() + 1
        && name[name.len() - extension.len() - 1] == b'.'
        && name[name.len() - extension.len()..].eq_ignore_ascii_case(extension)
}

fn has_segment(path: &str, segment: &str) -> bool {
    let segments: Vec<&str> = path.split('/').collect();
    let wanted: Vec<&str> = segment.split(['/', '\\']).collect();
    segments[..segments.len().saturating_sub(1)]
        .windows(wanted.len())
        .any(|window| {
            window
                .iter()
                .zip(&wanted)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        })
}

fn ends_with_path(path: &str, suffix: &str) -> bool {
    let Some(start) = path.len().checked_sub(suffix.len()) else {
        return false;
    };
    path.as_bytes()[start..].eq_ignore_ascii_case(suffix.as_bytes())
        && (start == 0 || path.as_bytes()[start - 1] == b'/')
}

enum Filter<'a> {
    Glob(Option<globset::GlobMatcher>),
    Extension(&'a str),
    Segment(&'a str),
    FilePath(&'a str),
    Text(String),
    Status(GitStatusFilter),
    Always,
    Not(Box<Filter<'a>>),
}

impl<'a> Filter<'a> {
    fn new(constraint: &Constraint<'a>) -> Self {
        match constraint {
            Constraint::Glob(glob) => Self::Glob(
                globset::Glob::new(glob)
                    .ok()
                    .map(|glob| glob.compile_matcher()),
            ),
            Constraint::Extension(extension) => Self::Extension(extension),
            Constraint::PathSegment(segment) => Self::Segment(segment),
            Constraint::FilePath(suffix) => Self::FilePath(suffix),
            Constraint::Text(text) => Self::Text(text.to_ascii_lowercase()),
            Constraint::GitStatus(status) => Self::Status(*status),
            Constraint::Not(inner) => Self::Not(Box::new(Self::new(inner))),
            Constraint::Parts(_) | Constraint::Exclude(_) | Constraint::FileType(_) => Self::Always,
        }
    }

    fn reads_status(&self) -> bool {
        match self {
            Self::Status(_) => true,
            Self::Not(inner) => inner.reads_status(),
            _ => false,
        }
    }

    fn accepts(&self, path: &str, name: &str, status: u8) -> bool {
        match self {
            Self::Glob(glob) => glob.as_ref().is_some_and(|glob| glob.is_match(path)),
            Self::Extension(extension) => extension_matches(name, extension),
            Self::Segment(segment) => has_segment(path, segment),
            Self::FilePath(suffix) => ends_with_path(path, suffix),
            Self::Text(text) => path.to_ascii_lowercase().contains(text.as_str()),
            Self::Status(wanted) => match wanted {
                GitStatusFilter::Modified => status & gitfacts::MODIFIED != 0,
                GitStatusFilter::Untracked => status & gitfacts::UNTRACKED != 0,
                GitStatusFilter::Staged => status & gitfacts::STAGED != 0,
                GitStatusFilter::Unmodified => status == 0,
            },
            Self::Always => true,
            Self::Not(inner) => !inner.accepts(path, name, status),
        }
    }
}

/// The filter words of a query: `*.ext` words are ORed, everything else must hold.
pub(crate) struct Filters<'a> {
    extensions: Vec<&'a str>,
    rest: Vec<Filter<'a>>,
}

impl<'a> Filters<'a> {
    pub(crate) fn new(constraints: &[Constraint<'a>]) -> Self {
        let mut extensions = Vec::new();
        let mut rest = Vec::new();
        for constraint in constraints {
            match constraint {
                Constraint::Extension(extension) => extensions.push(*extension),
                other => rest.push(Filter::new(other)),
            }
        }
        Self { extensions, rest }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.extensions.is_empty() && self.rest.is_empty()
    }

    /// Whether the answer depends on what `git status` said.
    pub(crate) fn reads_status(&self) -> bool {
        self.rest.iter().any(Filter::reads_status)
    }

    pub(crate) fn file_filter(&self, facts: &Facts) -> impl Fn(&Item) -> bool {
        let reads_status = self.reads_status();
        move |item| {
            let status = if reads_status {
                facts.status_of(&item.path)
            } else {
                0
            };
            self.accepts(&item.path, item.file_name(), status)
        }
    }

    fn accepts(&self, path: &str, name: &str, status: u8) -> bool {
        (self.extensions.is_empty()
            || self
                .extensions
                .iter()
                .any(|extension| extension_matches(name, extension)))
            && self
                .rest
                .iter()
                .all(|filter| filter.accepts(path, name, status))
    }
}

fn parts<'a>(query: &'a FFFQuery<'a>) -> Vec<&'a str> {
    match &query.fuzzy_query {
        FuzzyQuery::Text(text) => vec![*text],
        FuzzyQuery::Parts(parts) => parts.to_vec(),
        FuzzyQuery::Empty => Vec::new(),
    }
    .into_iter()
    .filter(|part| part.len() >= 2)
    .collect()
}

fn max_typos(query: &FFFQuery<'_>) -> u16 {
    let text = match &query.fuzzy_query {
        FuzzyQuery::Text(text) => text,
        FuzzyQuery::Parts(parts) if !parts.is_empty() => parts[0],
        _ => query.raw_query.trim(),
    };
    (u16::try_from(text.len()).unwrap_or(u16::MAX) / 4).clamp(2, 6)
}

fn config(parts: &[&str], max_typos: u16) -> Config {
    let upper = parts
        .iter()
        .any(|part| part.chars().any(char::is_uppercase));
    Config {
        max_typos: Some(max_typos),
        sort: SortStrategy::Unsorted,
        scoring: Scoring {
            capitalization_bonus: if upper { 8 } else { 0 },
            matching_case_bonus: if upper { 4 } else { 0 },
            ..Scoring::default()
        },
        ..Config::default()
    }
}

/// Every part must match; the score of several is their running average.
fn match_parts(parts: &[&str], paths: &[&str], config: &Config) -> Vec<Match> {
    let mut matches = Matcher::new(parts[0], config).match_list(paths);
    for part in &parts[1..] {
        let mut part_config = *config;
        let limit = u16::try_from(part.len()).unwrap_or(u16::MAX);
        part_config.max_typos = config.max_typos.map(|typos| typos.min(limit));
        let survivors: Vec<&str> = matches.iter().map(|m| paths[m.index as usize]).collect();
        matches = Matcher::new(*part, &part_config)
            .match_list(&survivors)
            .into_iter()
            .map(|found| {
                let previous = &matches[found.index as usize];
                let average =
                    (u32::from(previous.score) + u32::from(found.score)) / parts.len() as u32;
                Match {
                    index: previous.index,
                    score: u16::try_from(average).unwrap_or(u16::MAX),
                    end_col: previous.end_col,
                    exact: previous.exact && found.exact,
                }
            })
            .collect();
    }
    matches
}

fn is_entry_point(name: &str) -> bool {
    matches!(
        name,
        "mod.rs"
            | "lib.rs"
            | "main.rs"
            | "index.js"
            | "index.jsx"
            | "index.ts"
            | "index.tsx"
            | "index.mjs"
            | "index.cjs"
            | "index.vue"
            | "__init__.py"
            | "__main__.py"
            | "main.go"
            | "main.c"
            | "index.php"
            | "main.rb"
            | "index.rb"
    )
}

fn score_files<'a>(
    items: impl Iterator<Item = &'a Item>,
    query: &FFFQuery<'_>,
    facts: &Facts,
) -> Vec<Scored<'a>> {
    let filters = Filters::new(&query.constraints);
    let accepts = filters.file_filter(facts);
    let items: Vec<&Item> = items.filter(|item| accepts(item)).collect();
    let parts = parts(query);
    if parts.is_empty() {
        // fff matches no file when each of several words is a single letter.
        if matches!(&query.fuzzy_query, FuzzyQuery::Parts(words) if !words.is_empty()) {
            return Vec::new();
        }
        return items
            .into_iter()
            .map(|item| Scored {
                item,
                total: i64::from(facts.recency_of(&item.path)),
            })
            .collect();
    }
    let paths: Vec<&str> = items.iter().map(|item| &*item.path).collect();
    let config = config(&parts, max_typos(query));
    let matches = match_parts(&parts, &paths, &config);
    let needle = parts[0].as_bytes();
    let has_separator = parts.iter().any(|part| part.contains(['/', '\\']));
    let starts_in_name = |m: &Match, item: &Item| {
        usize::from(m.end_col).saturating_sub(needle.len() - 1) >= item.name as usize
    };

    // Matches that landed in a folder name get a second try against the file name.
    let mut fallback = std::collections::HashMap::new();
    if !has_separator && matches.len() <= FILENAME_FALLBACK_MAX {
        let (at, names): (Vec<usize>, Vec<&str>) = matches
            .iter()
            .enumerate()
            .filter(|(_, m)| !starts_in_name(m, items[m.index as usize]))
            .map(|(at, m)| (at, items[m.index as usize].file_name()))
            .unzip();
        for found in Matcher::new(parts[0], &config).match_list(&names) {
            fallback.insert(at[found.index as usize], found);
        }
    }

    matches
        .iter()
        .enumerate()
        .map(|(at, found)| {
            let item = items[found.index as usize];
            let name = item.file_name();
            let base = i64::from(found.score);
            let direct = starts_in_name(found, item);
            let second = fallback.get(&at);
            let exact = second.is_some_and(|m| m.exact)
                || (direct
                    && needle.len() == name.len()
                    && needle.eq_ignore_ascii_case(name.as_bytes()));
            let bonus = if exact {
                base / 5 * 2
            } else if direct || second.is_some() {
                let most = (base / 6).min(30);
                match second {
                    Some(m) => {
                        let possible = needle.len() as i64 * 16;
                        most * i64::from(m.score).min(possible) / possible
                    }
                    None => most,
                }
            } else if (5..=11).contains(&name.len()) && is_entry_point(name) {
                base * 5 / 100
            } else {
                0
            };
            // A query typed like a path rewards the paths that end the way it does.
            let mut alignment = 0;
            if has_separator {
                let suffix = needle
                    .iter()
                    .rev()
                    .zip(item.path.bytes().rev())
                    .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
                    .count();
                let coverage = suffix * 100 / needle.len();
                if suffix > 10 && coverage >= 30 {
                    alignment = base * coverage as i64 / 100;
                }
            }
            let changed = if facts.status_of(&item.path) & gitfacts::MODIFIED != 0 {
                base * 15 / 100
            } else {
                0
            };
            Scored {
                item,
                total: base + bonus + alignment + changed + i64::from(facts.recency_of(&item.path)),
            }
        })
        .collect()
}

fn score_dirs<'a>(items: &'a [Item], query: &FFFQuery<'_>) -> Vec<Scored<'a>> {
    let filters = Filters::new(&query.constraints);
    let items: Vec<&Item> = items
        .iter()
        .filter(|item| filters.accepts(&item.path, item.file_name(), 0))
        .collect();
    let parts = parts(query);
    if parts.is_empty() {
        return items
            .into_iter()
            .map(|item| Scored { item, total: 0 })
            .collect();
    }
    let paths: Vec<&str> = items.iter().map(|item| &*item.path).collect();
    let needle = parts[0].as_bytes();
    match_parts(&parts, &paths, &config(&parts, max_typos(query)))
        .iter()
        .map(|found| {
            let item = items[found.index as usize];
            let base = i64::from(found.score);
            let in_name =
                usize::from(found.end_col).saturating_sub(needle.len() - 1) >= item.name as usize;
            // The name of a folder ends in its `/`, as in fff: a bare word is never exact.
            let bonus = if in_name
                && needle.eq_ignore_ascii_case(item.path[item.name as usize..].as_bytes())
            {
                base / 5 * 2
            } else if in_name {
                base / 6
            } else {
                0
            };
            Scored {
                item,
                total: base + bonus,
            }
        })
        .collect()
}

/// Keeps the best `count`, in order. Returns how many matched.
fn best(scored: &mut Vec<Scored<'_>>, count: usize) -> usize {
    let matched = scored.len();
    let order = |a: &Scored<'_>, b: &Scored<'_>| {
        b.total
            .cmp(&a.total)
            .then_with(|| b.item.modified().cmp(&a.item.modified()))
            .then_with(|| a.item.path.cmp(&b.item.path))
    };
    if count < matched {
        if count > 0 {
            scored.select_nth_unstable_by(count - 1, order);
        }
        scored.truncate(count);
    }
    scored.sort_unstable_by(order);
    matched
}

fn found(item: &Item, kind: EntryKind) -> ProjectEntry {
    crate::types::entry(item.shown(), kind)
}

fn parse<'a>(query: &'a str, config: impl ParserConfig) -> FFFQuery<'a> {
    FFFQuery::parse(query, config)
}

fn search_once(
    view: &View,
    query: &str,
    limit: usize,
    kind: Option<EntryKind>,
    image_only: bool,
) -> Entries {
    let (index, facts) = (&*view.index, &*view.facts);
    let files = index
        .files
        .iter()
        .filter(|item| !image_only || is_project_icon_path(&item.path));
    if kind == Some(EntryKind::File) || image_only {
        let mut scored = score_files(files, &parse(query, FileSearchConfig), facts);
        let matched = best(&mut scored, limit);
        return Entries {
            truncated: matched > limit,
            entries: scored
                .iter()
                .map(|s| found(s.item, EntryKind::File))
                .collect(),
        };
    }
    if kind == Some(EntryKind::Directory) {
        let mut scored = score_dirs(&index.dirs, &parse(query, DirSearchConfig));
        let matched = best(&mut scored, limit);
        return Entries {
            truncated: matched > limit,
            entries: scored
                .iter()
                .map(|s| found(s.item, EntryKind::Directory))
                .collect(),
        };
    }
    let parsed = parse(query, FileSearchConfig);
    let mut found_dirs = if query.ends_with('/') {
        score_dirs(&index.dirs, &parse(query, DirSearchConfig))
    } else {
        score_dirs(&index.dirs, &parsed)
    };
    let mut found_files = if query.ends_with('/') {
        Vec::new()
    } else {
        score_files(files, &parsed, facts)
    };
    let matched = best(&mut found_files, limit) + best(&mut found_dirs, limit);
    let mut merged: Vec<(i64, ProjectEntry)> = found_files
        .iter()
        .map(|s| (s.total, found(s.item, EntryKind::File)))
        .chain(
            found_dirs
                .iter()
                .map(|s| (s.total, found(s.item, EntryKind::Directory))),
        )
        .collect();
    merged.sort_by_key(|(total, _)| std::cmp::Reverse(*total));
    merged.truncate(limit);
    Entries {
        truncated: matched > limit,
        entries: merged.into_iter().map(|(_, entry)| entry).collect(),
    }
}

/// Plain words match smart-case but globs case-sensitively, so only plain words fold.
fn lowercase_plain_words(query: &str) -> String {
    query
        .split_inclusive(char::is_whitespace)
        .map(|word| {
            let glob = word.contains(['*', '?'])
                || word.find('{').is_some_and(|open| {
                    word[open..]
                        .find([',', '}'])
                        .is_some_and(|at| word[open + at..].starts_with(','))
                });
            if glob {
                word.to_owned()
            } else {
                word.to_lowercase()
            }
        })
        .collect()
}

/// Searches names. `query` has already lost its `@`, `/` and `./` prefix.
pub(crate) fn search(
    view: &View,
    query: &str,
    limit: usize,
    kind: Option<EntryKind>,
    image_only: bool,
) -> Entries {
    // fff reads "[" and "{" as globs; dropping them still finds `[id]` and `a{b}`.
    let query = lowercase_plain_words(&query.replace('[', ""));
    let mut found = search_once(view, &query, limit, kind, image_only);
    if found.entries.is_empty() && query.contains('{') {
        let fuzzy = lowercase_plain_words(&query.replace('{', ""));
        found = search_once(view, &fuzzy, limit, kind, image_only);
    }
    found.truncated |= view.partial()
        || (view.facts.status_unknown
            && Filters::new(&parse(&query, FileSearchConfig).constraints).reads_status());
    found
}
