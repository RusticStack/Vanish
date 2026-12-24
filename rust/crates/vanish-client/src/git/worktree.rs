//! The folders chats work in: the project's own, and the worktrees made for them.

/// The parts of a path to compare by, and whether case counts. A backslash separates only on
/// Windows.
fn parts(path: &str) -> (Vec<String>, bool) {
    let windows = path.as_bytes().get(1) == Some(&b':') || path.starts_with('\\');
    let split = |separator: fn(char) -> bool| {
        path.split(separator)
            .filter(|part| !part.is_empty() && *part != ".")
            .map(|part| {
                if windows {
                    part.to_lowercase()
                } else {
                    part.to_owned()
                }
            })
            .collect()
    };
    if windows {
        (split(|c| c == '/' || c == '\\'), true)
    } else {
        (split(|c| c == '/'), false)
    }
}

/// Whether two paths name one folder.
#[must_use]
pub fn same(a: &str, b: &str) -> bool {
    a == b || parts(a) == parts(b)
}

/// Whether `path` is `folder` or lies in it.
#[must_use]
pub fn within(folder: &str, path: &str) -> bool {
    let (folder, path) = (parts(folder), parts(path));
    folder.1 == path.1 && path.0.starts_with(&folder.0)
}

/// Where `path` lies below `folder`, with slashes. None: it is the folder itself, or elsewhere.
#[must_use]
pub fn below(folder: &str, path: &str) -> Option<String> {
    let windows = parts(path).1;
    let rest: Vec<&str> = path
        .split(|c| c == '/' || (windows && c == '\\'))
        .filter(|part| !part.is_empty() && *part != ".")
        .skip(parts(folder).0.len())
        .collect();
    (within(folder, path) && !rest.is_empty()).then(|| rest.join("/"))
}

/// The folder's own name.
#[must_use]
pub fn name(path: &str) -> &str {
    let windows = path.as_bytes().get(1) == Some(&b':') || path.starts_with('\\');
    path.rsplit(|c| c == '/' || (windows && c == '\\'))
        .find(|part| !part.is_empty())
        .unwrap_or(path)
}

/// What is needed of a chat to know which worktrees are in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Used<'a> {
    pub thread: &'a str,
    pub project: Option<&'a str>,
    pub branch: Option<&'a str>,
    pub worktree: Option<&'a str>,
    /// Epoch milliseconds.
    pub updated_at: i64,
    pub archived: bool,
}

/// The worktree of the project that was worked in last, besides the one in use.
#[must_use]
pub fn previous<'a>(
    chats: impl IntoIterator<Item = Used<'a>>,
    project: &str,
    current: Option<&str>,
) -> Option<Used<'a>> {
    chats
        .into_iter()
        .filter(|chat| !chat.archived && chat.project == Some(project))
        .filter(|chat| {
            chat.worktree
                .is_some_and(|path| !current.is_some_and(|current| same(path, current)))
        })
        .max_by_key(|chat| chat.updated_at)
}

/// The worktree nobody uses once this chat is gone. Archived chats count: they can come back.
#[must_use]
pub fn left<'a>(
    chats: impl IntoIterator<Item = Used<'a>>,
    projects: &[&str],
    thread: &str,
) -> Option<&'a str> {
    let all: Vec<_> = chats.into_iter().collect();
    let path = all.iter().find(|chat| chat.thread == thread)?.worktree?;
    let shared = all
        .iter()
        .any(|chat| chat.thread != thread && chat.worktree.is_some_and(|other| same(other, path)))
        || projects.iter().any(|root| within(path, root));
    (!shared).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat<'a>(thread: &'a str, worktree: Option<&'a str>, updated_at: i64) -> Used<'a> {
        Used {
            thread,
            project: Some("harbor"),
            branch: Some("main"),
            worktree,
            updated_at,
            archived: false,
        }
    }

    #[test]
    fn windows_paths_ignore_case_and_separator() {
        assert!(same("C:\\work\\Harbor", "c:/work/harbor/"));
        assert!(!same("/work/Harbor", "/work/harbor"));
        assert!(within("C:/work", "c:\\work\\harbor"));
        assert!(!within("C:/work", "C:/workshop"));
        assert_eq!(name("C:\\work\\harbor\\"), "harbor");
        assert_eq!(name("/work/odd\\name"), "odd\\name");
        let inside = below("c:/work/Harbor/", "C:\\Work\\harbor\\Libs\\ui");
        assert_eq!(inside.as_deref(), Some("Libs/ui"));
        assert_eq!(below("/work/a", "/work/a/"), None);
        assert_eq!(below("/work/a", "/work/ab/c"), None);
    }

    #[test]
    fn the_previous_worktree_is_the_last_one_worked_in() {
        let chats = || {
            [
                chat("a", Some("/w/a"), 1),
                chat("b", Some("/w/b"), 3),
                chat("c", None, 9),
                Used {
                    archived: true,
                    ..chat("d", Some("/w/d"), 8)
                },
                Used {
                    project: Some("other"),
                    ..chat("e", Some("/w/e"), 7)
                },
            ]
        };
        assert_eq!(
            previous(chats(), "harbor", None).map(|c| c.thread),
            Some("b")
        );
        assert_eq!(
            previous(chats(), "harbor", Some("/w/b")).map(|c| c.thread),
            Some("a")
        );
        assert_eq!(previous(chats(), "none", None), None);
    }

    #[test]
    fn a_worktree_is_left_only_when_nobody_else_uses_it() {
        let alone = [chat("a", Some("/w/a"), 1), chat("b", Some("/w/b"), 1)];
        assert_eq!(left(alone.clone(), &["/p"], "a"), Some("/w/a"));
        assert_eq!(left(alone.clone(), &["/w/a/inner"], "a"), None);
        let both = [chat("a", Some("/w/a"), 1), chat("b", Some("/w/a/"), 1)];
        assert_eq!(left(both, &[], "a"), None);
        assert_eq!(left([chat("a", None, 1)], &[], "a"), None);
    }
}
