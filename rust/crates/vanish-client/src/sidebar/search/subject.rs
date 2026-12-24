//! How well a query fits a thread: its title first, then its pull requests, its branch, and the
//! project and server it belongs to (`scoreThreadSearch` in `paletteSearch.ts`).

use std::cmp::{Ordering, Reverse};

use crate::contracts::{OrchestrationV2ThreadOpens as Opens, ThreadLinkedPullRequest as Reference};
use crate::sidebar::model::Millis;
use crate::sidebar::pull_requests;
use crate::sidebar::thread::{Thread, millis};

use super::fields::{Fields, Fit, Query, Role, WHOLE_NAME, holds};
use super::reference::{self, Named};
use super::text::fold_words;
use super::token::WHOLE_WORD;

/// Names of new branches start like this until the thread has a title.
const BRANCH_PREFIXES: [&str; 2] = ["t3", "t3code"];

/// A pull request as the search knows it.
#[derive(Debug)]
pub(super) struct PullRequest<'a> {
    pub number: u64,
    pub title: Option<&'a str>,
    /// `owner/repo#12` and its addresses.
    pub references: Vec<String>,
}

impl<'a> PullRequest<'a> {
    fn new(repository: &str, number: u64, url: &str, title: Option<&'a str>) -> Self {
        Self {
            number,
            title: title.filter(|title| !title.is_empty()),
            references: vec![format!("{repository}#{number}"), url.to_owned()],
        }
    }

    fn of(reference: &'a Reference) -> Self {
        let read = reference.snapshot.as_ref();
        Self::new(
            &reference.repository,
            reference.number,
            &reference.url,
            read.map(|snapshot| snapshot.title.as_str()),
        )
    }
}

/// A thread's pull requests, the last changed first, and before them the one of its branch when
/// it is not among them.
fn pull_requests_of<'a>(thread: &Thread<'a>) -> Vec<PullRequest<'a>> {
    /// Threads can collect many; only these count with their titles.
    const TITLED: usize = 3;
    let shell = thread.shell;
    let branch = shell.branch_pull_request.as_ref().and_then(Option::as_ref);
    let links = shell.pull_requests.as_deref().unwrap_or_default();
    if links.is_empty() {
        let linked = shell.linked_pull_request.as_ref().and_then(Option::as_ref);
        return branch
            .into_iter()
            .chain(linked)
            .map(PullRequest::of)
            .collect();
    }
    let of_branch = branch.and_then(|branch| {
        let host = pull_requests::host(&branch.url)?;
        links.iter().find(|link| {
            link.number == branch.number
                && link.repository.to_lowercase() == branch.repository.to_lowercase()
                && pull_requests::host(&link.url) == Some(host)
        })
    });
    let mut visible: Vec<_> = pull_requests::visible(shell).collect();
    visible.sort_by_cached_key(|link| Reverse(pull_requests::updated_at(link)));
    let linked = visible.into_iter().enumerate().map(|(at, link)| {
        let title = link.snapshot.as_ref().filter(|_| at < TITLED);
        let title = title.map(|snapshot| snapshot.title.as_str());
        let mut entry = PullRequest::new(&link.repository, link.number, &link.url, title);
        if let (Some(branch), Some(same)) = (branch, of_branch)
            && std::ptr::eq(link, same)
            && link.url != branch.url
        {
            entry.references.push(branch.url.clone());
        }
        entry
    });
    let alone = branch.filter(|_| of_branch.is_none()).map(PullRequest::of);
    alone.into_iter().chain(linked).collect()
}

/// A branch without the prefix that all new branches share.
fn short_branch(branch: &str) -> &str {
    BRANCH_PREFIXES
        .iter()
        .find_map(|prefix| {
            let rest = branch.strip_prefix(prefix)?;
            let is_flat = *prefix == BRANCH_PREFIXES[0];
            let path = rest
                .strip_prefix('/')
                .filter(|rest| !rest.is_empty() && !rest.starts_with(super::text::is_space));
            path.or_else(|| {
                rest.strip_prefix('-')
                    .filter(|rest| is_flat && rest.len() == 8 && is_hex(rest))
            })
        })
        .unwrap_or(branch)
}

fn is_hex(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// A thread as the search sees it, taken apart once for all passes.
#[derive(Debug)]
pub(super) struct Subject<'a> {
    id: &'a str,
    fields: Fields<'a>,
    pub pull_requests: Vec<PullRequest<'a>>,
    branch: Option<&'a str>,
    project: Option<&'a str>,
    server: Option<&'a str>,
    usage: f64,
    settled: bool,
}

impl<'a> Subject<'a> {
    pub fn new(
        thread: &Thread<'a>,
        project: Option<&'a str>,
        server: Option<&'a str>,
        now: Millis,
    ) -> Self {
        let shell = thread.shell;
        let some = |text: &&str| !text.is_empty();
        let pull_requests = pull_requests_of(thread);
        let branch = shell.branch.as_deref().map(short_branch).filter(some);
        let (project, server) = (project.filter(some), server.filter(some));
        let mut fields = Fields::new(&shell.title, Role::Name);
        for pull_request in &pull_requests {
            fields.add(&format!("#{}", pull_request.number), 1.0, Role::Content);
            if let Some(title) = pull_request.title {
                fields.add(title, 0.5, Role::Content);
            }
        }
        if let Some(branch) = branch {
            fields.add(branch, 0.6, Role::Content);
        }
        for context in [project, server].into_iter().flatten() {
            fields.add(context, 0.25, Role::Context);
        }
        Self {
            id: shell.id.as_str(),
            fields,
            pull_requests,
            branch,
            project,
            server,
            usage: usage(thread, now),
            settled: thread.is_settled(),
        }
    }

    /// The pull request a query names, by number, reference or link.
    pub fn named(&self, query: &ThreadQuery) -> Option<&PullRequest<'a>> {
        let named = query.named.as_ref()?;
        self.pull_requests.iter().find(|entry| named.names(entry))
    }

    pub fn fit(&self, query: &ThreadQuery, typos: bool) -> Option<Match> {
        let fit = self.fields.fit(&query.fields, typos);
        if self.named(query).is_some() {
            return Some(self.matched(WHOLE_NAME, true, true).linked());
        }
        let Some(fit) = fit else {
            return self
                .is_referred(query)
                .then(|| self.matched(0.6, false, true));
        };
        // Words scattered over several texts are no match unless one of them explains it.
        let is_scattered = !fit.in_name && query.fields.tokens.len() > 1;
        if is_scattered && !self.explains(query, typos) {
            return None;
        }
        let Fit {
            quality,
            whole_words,
            strong,
            context_only,
            ..
        } = fit;
        Some(Match {
            context_only,
            ..self.matched(quality, whole_words, strong)
        })
    }

    /// How much its use counts; more than this says nothing more.
    pub fn boost(&self) -> f64 {
        const MOST: f64 = 2.5;
        self.usage.min(MOST)
    }

    fn matched(&self, quality: f64, whole_words: bool, strong: bool) -> Match {
        Match {
            quality,
            score: quality * self.boost(),
            whole_words,
            strong,
            linked: false,
            context_only: false,
            settled: self.settled,
            usage: self.usage,
        }
    }

    fn is_referred(&self, query: &ThreadQuery) -> bool {
        let references = self
            .pull_requests
            .iter()
            .flat_map(|entry| entry.references.iter().map(String::as_str));
        std::iter::once(self.id)
            .chain(references)
            .any(|reference| reference::is_part_of(reference, &query.words))
    }

    /// Whether one text other than the title holds the query, or what its project and server
    /// leave of it.
    fn explains(&self, query: &ThreadQuery, typos: bool) -> bool {
        let any_holds = |query: &Query| {
            self.pull_requests.iter().any(|entry| {
                let title = entry
                    .title
                    .map_or_else(String::new, |title| format!(" {title}"));
                holds(&format!("#{}{title}", entry.number), query, typos)
            }) || [self.branch, self.project, self.server]
                .into_iter()
                .flatten()
                .any(|text| holds(text, query, typos))
        };
        if any_holds(&query.fields) {
            return true;
        }
        let mut in_project = false;
        let mut in_server = false;
        let mut rest: Vec<&str> = Vec::new();
        for (word, token) in query.field_words.split(' ').zip(&query.fields.tokens) {
            if query.fields.is_optional(token) {
                continue;
            }
            let word_query = Query::new(word, false);
            let is_in =
                |text: Option<&str>| text.is_some_and(|text| holds(text, &word_query, typos));
            if is_in(self.project) {
                in_project = true;
            } else if is_in(self.server) {
                in_server = true;
            } else {
                rest.push(word);
            }
        }
        if rest.is_empty() {
            return in_project;
        }
        (in_project || in_server) && any_holds(&Query::new(&rest.join(" "), false))
    }
}

/// How often and how lately the user was in a thread.
fn usage(thread: &Thread, now: Millis) -> f64 {
    let shell = thread.shell;
    let opens: Option<&Opens> = shell.opens.as_ref().and_then(Option::as_ref);
    let is_authored_known = shell.latest_user_authored_message_at.is_some();
    let authored = millis(shell.latest_user_authored_message_at.flatten());
    let prompted = millis(shell.latest_user_message_at);
    // An agent or a schedule started it, and nobody has looked at it.
    if prompted.is_some() && is_authored_known && authored.is_none() && opens.is_none() {
        return 0.65;
    }
    let active = if is_authored_known {
        authored.unwrap_or_else(|| thread.created())
    } else {
        prompted.unwrap_or_else(|| shell.updated_at.epoch_millis())
    };
    let opened = opens.map_or(0.0, |opens| {
        let at = opens.scored_at.unwrap_or(opens.opened_at);
        opens.score * decay(now as f64 - at)
    });
    let often = if opened > 0.0 {
        0.5 * (1.0 + opened).log2()
    } else {
        0.0
    };
    let pinned = if thread.is_pinned() { 0.15 } else { 0.0 };
    let settled = if thread.is_settled() { 0.15 } else { 0.0 };
    1.0 + decay((now - active) as f64) + often + (pinned - settled)
}

/// Halves every two weeks.
fn decay(age: f64) -> f64 {
    const HALF_LIFE: f64 = 14.0 * 24.0 * 60.0 * 60.0 * 1000.0;
    (-age.max(0.0) / HALF_LIFE).exp2()
}

/// What a user typed, prepared for all threads.
#[derive(Debug)]
pub(super) struct ThreadQuery {
    /// Folded, without quotes around it.
    words: String,
    /// Without the "pr" and "#" of a number and the prefix of a branch.
    field_words: String,
    fields: Query,
    named: Option<Named>,
}

impl ThreadQuery {
    pub fn new(words: &str, exact: bool) -> Self {
        let stripped = reference::strip_kind(words);
        let stripped = stripped.strip_prefix('#').map_or(stripped, str::trim_start);
        let field_words: Vec<&str> = short_branch(stripped)
            .split(' ')
            .map(|word| {
                word.strip_prefix(BRANCH_PREFIXES[0])
                    .and_then(|rest| rest.strip_prefix('-'))
                    .filter(|rest| rest.len() <= 8 && is_hex(rest))
                    .unwrap_or(word)
            })
            .collect();
        let field_words = field_words.join(" ");
        Self {
            fields: Query::new(&field_words, exact),
            named: Named::parse(words),
            field_words,
            words: words.to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Match {
    quality: f64,
    score: f64,
    whole_words: bool,
    /// Good enough that nobody has to guess at typos.
    pub strong: bool,
    linked: bool,
    /// Only its project or server matches.
    pub context_only: bool,
    settled: bool,
    usage: f64,
}

impl Match {
    /// Of a thing nobody counts the use of.
    pub fn of_name(fit: Fit) -> Self {
        Self {
            quality: fit.quality,
            score: fit.quality,
            // Its quality says it all.
            whole_words: fit.quality >= WHOLE_WORD,
            strong: fit.strong,
            linked: false,
            context_only: false,
            settled: false,
            usage: 0.0,
        }
    }

    fn linked(self) -> Self {
        Self {
            linked: true,
            ..self
        }
    }

    /// The best first.
    pub fn compare(&self, other: &Self) -> Ordering {
        /// Slightly better must not beat much more used, so quality comes in steps.
        fn class(quality: f64) -> u8 {
            match quality {
                quality if quality >= WHOLE_NAME => 3,
                quality if quality >= 0.7 => 2,
                quality if quality >= 0.4 => 1,
                _ => 0,
            }
        }
        (other.linked.cmp(&self.linked))
            .then_with(|| class(other.quality).cmp(&class(self.quality)))
            .then_with(|| other.whole_words.cmp(&self.whole_words))
            .then_with(|| other.score.total_cmp(&self.score))
            .then_with(|| self.settled.cmp(&other.settled))
            .then_with(|| other.usage.total_cmp(&self.usage))
    }
}

/// A typed query folded, and whether it stands in double quotes; None when nothing is left.
pub(super) fn fold_query(typed: &str) -> Option<(String, bool)> {
    let words = fold_words(unquoted(typed));
    (!words.is_empty()).then(|| (words, is_exact(typed)))
}

/// Without the quotes and spaces around it.
pub(super) fn unquoted(typed: &str) -> &str {
    typed.trim_matches(|c| {
        matches!(c, '"' | '\'' | '`' | '“' | '”' | '‘' | '’') || super::text::is_space(c)
    })
}

pub(super) fn is_exact(typed: &str) -> bool {
    let typed = typed.trim_matches(super::text::is_space);
    typed.encode_utf16().count() > 2
        && typed.starts_with(['"', '“', '”'])
        && typed.ends_with(['"', '“', '”'])
}

/// The name of a project's folder path a user may type, without their own home folder.
pub(super) fn path_term(root: &str) -> String {
    let root = root.replace('\\', "/");
    let bytes = root.as_bytes();
    let has_drive =
        bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':');
    let path = if has_drive { &root[2..] } else { &root };
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let lower: Vec<String> = parts.iter().map(|part| part.to_lowercase()).collect();
    let lower: Vec<&str> = lower.iter().map(String::as_str).collect();
    let home = match lower.as_slice() {
        ["users" | "home", ..] => 2,
        ["root", ..] => 1,
        ["var", "home", ..] => 3,
        ["mnt", drive, "users", ..] if drive.len() == 1 => 4,
        _ => 0,
    };
    parts[home.min(parts.len())..].join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_branch_goes_by_what_follows_its_prefix() {
        for (branch, short) in [
            ("t3/fix-login", "fix-login"),
            ("t3code/pr-12/x", "pr-12/x"),
            ("t3-0a1b2c3d", "0a1b2c3d"),
            ("t3-feature", "t3-feature"),
            ("t3code-0a1b2c3d", "t3code-0a1b2c3d"),
            ("main", "main"),
        ] {
            assert_eq!(short_branch(branch), short);
        }
    }

    #[test]
    fn a_path_leaves_out_the_home_folder() {
        for (path, term) in [
            (r"C:\Users\sam\code\web", "code/web"),
            ("/home/sam/code", "code"),
            ("/root/x", "x"),
            ("/mnt/c/Users/sam/app/", "app"),
            ("/srv/app", "srv/app"),
            ("/", ""),
        ] {
            assert_eq!(path_term(path), term);
        }
    }

    #[test]
    fn quotes_ask_for_the_words_together() {
        let folded = |typed| fold_query(typed);
        assert_eq!(folded(" Fix  Login "), Some(("fix login".into(), false)));
        assert_eq!(folded("“Fix Login”"), Some(("fix login".into(), true)));
        assert_eq!(folded("'fix'"), Some(("fix".into(), false)));
        assert_eq!(folded("\"\""), None);
    }
}
