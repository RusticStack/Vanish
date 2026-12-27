//! How well a query fits a thread: its title first, then its pull requests, its branch, and the
//! project and server it belongs to.

use std::cmp::{Ordering, Reverse};
use std::fmt::Write as _;

use crate::contracts::{OrchestrationV2ThreadOpens as Opens, ThreadLinkedPullRequest as Reference};
use crate::sidebar::model::Millis;
use crate::sidebar::pull_requests;
use crate::sidebar::thread::{Thread, millis};

use super::fields::{Fields, Fit, Query, Role, WHOLE_NAME, holds_in};
use super::reference::{self, Named};
use super::text::fold_words;
use super::token::WHOLE_WORD;

/// Names of new branches start like this until the thread has a title.
const BRANCH_PREFIX: &str = "vanish";

/// Formats `value` into `buf` without heap allocation.
pub(super) fn fmt_u64(mut value: u64, buf: &mut [u8; 20]) -> &str {
    let mut at = buf.len();
    loop {
        at -= 1;
        buf[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    // SAFETY/no-unsafe: bytes are ASCII digits '0'..='9'.
    std::str::from_utf8(&buf[at..]).unwrap_or("")
}

fn fmt_hash_u64(value: u64, buf: &mut [u8; 21]) -> &str {
    let mut digits = [0u8; 20];
    let text = fmt_u64(value, &mut digits);
    buf[0] = b'#';
    buf[1..1 + text.len()].copy_from_slice(text.as_bytes());
    std::str::from_utf8(&buf[..1 + text.len()]).unwrap_or("#")
}

/// A pull request as the search knows it, borrowing from the thread shell.
#[derive(Debug, Clone, Copy)]
pub(super) struct PullRequest<'a> {
    pub number: u64,
    pub repository: &'a str,
    pub url: &'a str,
    pub extra_url: Option<&'a str>,
    pub title: Option<&'a str>,
}

impl<'a> PullRequest<'a> {
    fn new(
        repository: &'a str,
        number: u64,
        url: &'a str,
        extra_url: Option<&'a str>,
        title: Option<&'a str>,
    ) -> Self {
        Self {
            number,
            repository,
            url,
            extra_url,
            title: title.filter(|title| !title.is_empty()),
        }
    }

    fn of(reference: &'a Reference) -> Self {
        let read = reference.snapshot.as_ref();
        Self::new(
            &reference.repository,
            reference.number,
            &reference.url,
            None,
            read.map(|snapshot| snapshot.title.as_str()),
        )
    }

    pub fn for_each_reference(
        &self,
        buf: &mut String,
        mut check: impl FnMut(&str) -> bool,
    ) -> bool {
        buf.clear();
        let _ = write!(buf, "{}#{}", self.repository, self.number);
        if check(buf) || check(self.url) {
            return true;
        }
        self.extra_url.is_some_and(check)
    }
}

/// Fills `out` with a thread's pull requests, the last changed first, and before them the one of
/// its branch when it is not among them.
pub(super) fn fill_pull_requests<'a>(thread: &Thread<'a>, out: &mut Vec<PullRequest<'a>>) {
    /// Threads can collect many; only these count with their titles.
    const TITLED: usize = 3;
    out.clear();
    let shell = thread.shell;
    let branch = shell.branch_pull_request.as_ref().and_then(Option::as_ref);
    let links = shell.pull_requests.as_deref().unwrap_or_default();
    if links.is_empty() {
        let linked = shell.linked_pull_request.as_ref().and_then(Option::as_ref);
        out.extend(branch.into_iter().chain(linked).map(PullRequest::of));
        return;
    }
    let of_branch = branch.and_then(|branch| {
        let host = pull_requests::host(&branch.url)?;
        links.iter().find(|link| {
            link.number == branch.number
                && link.repository.eq_ignore_ascii_case(&branch.repository)
                && pull_requests::host(&link.url) == Some(host)
        })
    });
    let mut visible: Vec<_> = pull_requests::visible(shell).collect();
    visible.sort_by_cached_key(|link| Reverse(pull_requests::updated_at(link)));
    if let Some(branch) = branch
        && of_branch.is_none()
    {
        out.push(PullRequest::of(branch));
    }
    for (at, link) in visible.into_iter().enumerate() {
        let title = link.snapshot.as_ref().filter(|_| at < TITLED);
        let title = title.map(|snapshot| snapshot.title.as_str());
        let extra_url = match (branch, of_branch) {
            (Some(branch), Some(same)) if std::ptr::eq(link, same) && link.url != branch.url => {
                Some(branch.url.as_str())
            }
            _ => None,
        };
        out.push(PullRequest::new(
            &link.repository,
            link.number,
            &link.url,
            extra_url,
            title,
        ));
    }
}

/// A branch without the prefix that all new branches share.
fn short_branch(branch: &str) -> &str {
    branch
        .strip_prefix(BRANCH_PREFIX)
        .and_then(|rest| {
            let path = rest
                .strip_prefix('/')
                .filter(|rest| !rest.is_empty() && !rest.starts_with(super::text::is_space));
            path.or_else(|| {
                rest.strip_prefix('-')
                    .filter(|rest| rest.len() == 8 && is_hex(rest))
            })
        })
        .unwrap_or(branch)
}

fn is_hex(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// Reusable heap buffers for scoring threads without allocating per thread.
pub(super) struct SubjectScratch {
    fields: Fields,
    holds_fields: Fields,
    text_buf: String,
    ref_buf: String,
    rest_words: Vec<String>,
}

pub struct ThreadSubject<'a> {
    pub thread: &'a Thread<'a>,
    pub pull_requests: &'a [PullRequest<'a>],
    pub project: Option<&'a str>,
    pub server: Option<&'a str>,
    pub usage: f64,
    pub settled: bool,
}

impl SubjectScratch {
    pub fn new() -> Self {
        Self {
            fields: Fields::empty(),
            holds_fields: Fields::empty(),
            text_buf: String::new(),
            ref_buf: String::new(),
            rest_words: Vec::new(),
        }
    }

    pub fn fit_thread(
        &mut self,
        subject: ThreadSubject<'_>,
        query: &ThreadQuery,
        typos: bool,
    ) -> Option<Match> {
        let ThreadSubject {
            thread,
            pull_requests,
            project,
            server,
            usage,
            settled,
        } = subject;
        let shell = thread.shell;
        let some = |text: &&str| !text.is_empty();
        let branch = shell.branch.as_deref().map(short_branch).filter(some);
        let (project, server) = (project.filter(some), server.filter(some));
        let title = shell.title.as_str();
        self.fields.reset(title, Role::Name);
        let mut num_buf = [0u8; 21];
        for pull_request in pull_requests {
            self.fields.add(
                title,
                fmt_hash_u64(pull_request.number, &mut num_buf),
                1.0,
                Role::Content,
            );
            if let Some(pr_title) = pull_request.title {
                self.fields.add(title, pr_title, 0.5, Role::Content);
            }
        }
        if let Some(branch) = branch {
            self.fields.add(title, branch, 0.6, Role::Content);
        }
        for context in [project, server].into_iter().flatten() {
            self.fields.add(title, context, 0.25, Role::Context);
        }
        let fit = self.fields.fit(&query.fields, typos);
        if named_in(pull_requests, query).is_some() {
            return Some(matched(WHOLE_NAME, true, true, settled, usage).linked());
        }
        let Some(fit) = fit else {
            return (query.words_utf16 >= 8
                && self.is_referred(shell.id.as_str(), pull_requests, &query.words))
            .then(|| matched(0.6, false, true, settled, usage));
        };
        // Words scattered over several texts are no match unless one of them explains it.
        let is_scattered = !fit.in_name && query.fields.tokens.len() > 1;
        if is_scattered && !self.explains(pull_requests, branch, project, server, query, typos) {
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
            ..matched(quality, whole_words, strong, settled, usage)
        })
    }

    fn is_referred(&mut self, id: &str, pull_requests: &[PullRequest<'_>], words: &str) -> bool {
        if reference::is_part_of(id, words) {
            return true;
        }
        let buf = &mut self.ref_buf;
        pull_requests
            .iter()
            .any(|entry| entry.for_each_reference(buf, |r| reference::is_part_of(r, words)))
    }

    /// Whether one text other than the title holds the query, or what its project and server
    /// leave of it.
    fn explains(
        &mut self,
        pull_requests: &[PullRequest<'_>],
        branch: Option<&str>,
        project: Option<&str>,
        server: Option<&str>,
        query: &ThreadQuery,
        typos: bool,
    ) -> bool {
        let any_holds = |this: &mut Self, query: &Query| {
            for entry in pull_requests {
                this.text_buf.clear();
                match entry.title {
                    Some(title) => {
                        let _ = write!(this.text_buf, "#{} {title}", entry.number);
                    }
                    None => {
                        let _ = write!(this.text_buf, "#{}", entry.number);
                    }
                }
                if holds_in(&mut this.holds_fields, &this.text_buf, query, typos) {
                    return true;
                }
            }
            for text in [branch, project, server].into_iter().flatten() {
                if holds_in(&mut this.holds_fields, text, query, typos) {
                    return true;
                }
            }
            false
        };
        if any_holds(self, &query.fields) {
            return true;
        }
        let mut in_project = false;
        let mut in_server = false;
        self.rest_words.clear();
        for (word, token) in query.field_words.split(' ').zip(&query.fields.tokens) {
            if query.fields.is_optional(token) {
                continue;
            }
            let word_query = Query::new(word, false);
            let is_in = |fields: &mut Fields, text: Option<&str>| {
                text.is_some_and(|text| holds_in(fields, text, &word_query, typos))
            };
            if is_in(&mut self.holds_fields, project) {
                in_project = true;
            } else if is_in(&mut self.holds_fields, server) {
                in_server = true;
            } else {
                self.rest_words.push(word.to_owned());
            }
        }
        if self.rest_words.is_empty() {
            return in_project;
        }
        if !(in_project || in_server) {
            return false;
        }
        let rest_joined = self.rest_words.join(" ");
        any_holds(self, &Query::new(&rest_joined, false))
    }
}

/// The pull request a query names, by number, reference or link.
pub(super) fn named_in<'a>(
    pull_requests: &[PullRequest<'a>],
    query: &ThreadQuery,
) -> Option<PullRequest<'a>> {
    let named = query.named.as_ref()?;
    pull_requests
        .iter()
        .copied()
        .find(|entry| named.names(entry))
}

fn matched(quality: f64, whole_words: bool, strong: bool, settled: bool, usage: f64) -> Match {
    Match {
        quality,
        score: quality * boost(usage),
        whole_words,
        strong,
        linked: false,
        context_only: false,
        settled,
        usage,
    }
}

/// How much its use counts; more than this says nothing more.
pub(super) fn boost(usage: f64) -> f64 {
    const MOST: f64 = 2.5;
    usage.min(MOST)
}

/// How often and how lately the user was in a thread.
pub(super) fn usage(thread: &Thread, now: Millis) -> f64 {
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
    words_utf16: usize,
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
                word.strip_prefix(BRANCH_PREFIX)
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
            words_utf16: words.encode_utf16().count(),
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
            ("vanish/fix-login", "fix-login"),
            ("vanish/pr-12/x", "pr-12/x"),
            ("vanish-0a1b2c3d", "0a1b2c3d"),
            ("vanish-feature", "vanish-feature"),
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
