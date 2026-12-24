//! The file that a path written in a chat means. Agents shorten paths, write them as seen from
//! their repository, or as seen from a folder they had gone to.

use super::paths::{is_absolute, is_windows, within};

/// The files that a search of a folder found, as seen from it.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub root: String,
    pub files: Vec<String>,
}

fn plain(path: &str) -> String {
    path.replace('\\', "/")
}

fn name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Whether it is a file's name alone.
#[must_use]
pub fn is_name(path: &str) -> bool {
    !matches!(path, "" | "." | "..") && !path.contains(['/', '\\'])
}

/// What to look for in a folder. None: the path says itself where its file is.
#[must_use]
pub fn query(path: &str, root: &str) -> Option<String> {
    let path = path.trim();
    let exact = ["./", "../", "~/", ".\\", "..\\", "~\\"];
    if path.is_empty()
        || is_absolute(path)
        || path.ends_with(['/', '\\'])
        || exact.iter().any(|start| path.starts_with(start))
    {
        return None;
    }
    Some(past_root(path, root).unwrap_or_else(|| path.to_owned()))
}

/// The rest of a path that starts with the end of its folder's own path, as one does that is seen
/// from the repository a project is a folder of.
fn past_root(path: &str, root: &str) -> Option<String> {
    let parts: Vec<&str> = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    let above: Vec<&str> = root
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    let same =
        |a: &str, b: &str| a == b || (is_windows(root) && a.to_lowercase() == b.to_lowercase());
    (1..=above.len().min(parts.len().saturating_sub(1)))
        .rev()
        .find(|count| {
            let end = &above[above.len() - count..];
            end.iter().zip(&parts).all(|(a, b)| same(a, b))
        })
        .map(|count| parts[count..].join("/"))
}

/// The one file that is meant, as seen from the folder.
#[must_use]
pub fn pick<'a>(path: &str, found: &'a Found) -> Option<&'a str> {
    let path = path.trim();
    if is_name(path) {
        return named(path, &found.files);
    }
    match ending(path, found)[..] {
        [only] => Some(only),
        _ => None,
    }
}

/// The first file with this name, which a search puts first, else the only one with other capitals.
fn named<'a>(wanted: &str, files: &'a [String]) -> Option<&'a str> {
    let exact = files.iter().find(|file| name(file) == wanted);
    exact.map(String::as_str).or_else(|| {
        let folded = wanted.to_lowercase();
        let mut like = files
            .iter()
            .filter(|file| name(file).to_lowercase() == folded);
        like.next()
            .filter(|_| like.next().is_none())
            .map(String::as_str)
    })
}

fn ending<'a>(path: &str, found: &'a Found) -> Vec<&'a str> {
    if let Some(rest) = past_root(path, &found.root) {
        let windows = is_windows(&found.root);
        let key = |path: &str| {
            if windows {
                plain(path).to_lowercase()
            } else {
                plain(path)
            }
        };
        let rest = key(&rest);
        if let Some(file) = found.files.iter().find(|file| key(file) == rest) {
            return vec![file];
        }
    }
    like(path, &found.files, plain)
}

/// The files whose path is this one or ends with it.
fn like<'a>(path: &str, files: &'a [String], key: impl Fn(&str) -> String) -> Vec<&'a str> {
    let end = key(path);
    let whole = files.iter().map(String::as_str);
    whole
        .filter(|file| {
            let file = key(file);
            let rest = file.strip_suffix(&end);
            rest.is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
        })
        .collect()
}

/// The whole paths of files, each once however it is written.
#[derive(Default)]
struct Wholes(Vec<(String, String)>);

impl Wholes {
    fn add(&mut self, root: &str, file: &str) {
        let whole = within(root, file);
        let key = if is_windows(&whole) {
            plain(&whole)
        } else {
            whole.clone()
        };
        if self.0.iter().all(|(known, _)| *known != key) {
            self.0.push((key, whole));
        }
    }

    fn only(mut self) -> Option<String> {
        let last = self.0.pop();
        last.filter(|_| self.0.is_empty()).map(|(_, whole)| whole)
    }
}

/// The whole path of the one file that is meant in any of these folders. None when they have
/// different ones. A folder in another one finds the same file, which is still one.
#[must_use]
pub fn pick_everywhere(path: &str, all: &[Found]) -> Option<String> {
    let path = path.trim();
    let mut wholes = Wholes::default();
    if !is_name(path) {
        for found in all {
            for file in ending(path, found) {
                wholes.add(&found.root, file);
            }
        }
        return wholes.only();
    }
    let folded = path.to_lowercase();
    let same = |file: &&String| name(file).to_lowercase() == folded;
    let with: Vec<&Found> = all
        .iter()
        .filter(|found| found.files.iter().any(|file| same(&file)))
        .collect();
    for found in &with {
        if let Some(file) = named(path, &found.files) {
            wholes.add(&found.root, file);
        }
        // What is picked in one folder must not hide the file of another.
        if with.len() > 1 {
            for file in found.files.iter().filter(same) {
                wholes.add(&found.root, file);
            }
        }
    }
    wholes.only()
}

/// The whole path of the one file that a path with a folder means whatever its capitals are, as
/// Windows reads paths: in the chat's folder, which comes first, else in all.
#[must_use]
pub fn pick_any_case(path: &str, all: &[Found]) -> Option<String> {
    let path = path.trim();
    if is_name(path) {
        return None;
    }
    let mut wholes = Wholes::default();
    for (at, found) in all.iter().enumerate() {
        if !is_windows(&found.root) {
            continue;
        }
        let files = like(path, &found.files, |path| plain(path).to_lowercase());
        if let (0, [only]) = (at, &files[..]) {
            return Some(within(&found.root, only));
        }
        for file in files {
            wholes.add(&found.root, file);
        }
    }
    wholes.only()
}

/// As many paths as the server looks at in one question.
pub const AT_ONCE: usize = 64;

/// The folders these commands went to, for commands and folders with the latest first.
#[must_use]
pub fn gone_to<'a>(commands: impl IntoIterator<Item = &'a str>, root: &str) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    for command in commands {
        for operand in operands(command).iter().rev() {
            let folder = folder_of(operand, root);
            if let Some(folder) = folder.filter(|folder| !folders.contains(folder)) {
                folders.push(folder);
                if folders.len() == AT_ONCE {
                    return folders;
                }
            }
        }
    }
    folders
}

/// The home folder that a path lies in.
fn home(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    match parts[..] {
        ["", "root", ..] => Some("/root".to_owned()),
        ["", "home" | "Users", user, ..] if !user.is_empty() => {
            Some(format!("/{}/{user}", parts[1]))
        }
        [drive, users, user, ..]
            if is_windows(path) && users.eq_ignore_ascii_case("users") && !user.is_empty() =>
        {
            Some(format!("{drive}\\{users}\\{user}"))
        }
        _ => None,
    }
}

/// The folder an operand of `cd` names by itself.
fn folder_of(operand: &str, root: &str) -> Option<String> {
    let windows = is_windows(root);
    let from_home = operand
        .strip_prefix("~/")
        .or_else(|| operand.strip_prefix("~\\").filter(|_| windows));
    let path = if operand == "~" {
        home(root)?
    } else if let Some(rest) = from_home {
        within(&home(root)?, rest)
    } else if operand.starts_with(['"', '\'']) {
        operand.get(1..operand.len() - 1)?.to_owned()
    } else {
        operand.to_owned()
    };
    // Only the shell knows what these become.
    let written = !path.contains(['$', '`', '*', '?', '[', ']', '{', '}', '"', '\'']);
    // Another computer's folder would be asked for over the network.
    let network = path.starts_with("//") || path.starts_with("\\\\");
    let other = path.contains('\\') && !is_windows_drive(&path);
    (is_absolute(&path) && written && !network && !other).then_some(path)
}

fn is_windows_drive(path: &str) -> bool {
    path.as_bytes().get(1) == Some(&b':')
}

/// What the `cd` commands of a script are given, in order, also in `sh -c "…"`.
fn operands(script: &str) -> Vec<String> {
    let mut all = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut open = false;
    let mut before = None;
    let mut rest = script;
    while let Some(first) = rest.chars().next() {
        let starts =
            before.is_none_or(|before: char| before.is_whitespace() || ";&|()".contains(before));
        let token = match first {
            '#' if starts => &rest[..rest.find('\n').unwrap_or(rest.len())],
            '"' | '\'' => match rest[1..].find(first) {
                Some(end) => &rest[..end + 2],
                // The quote is not closed.
                None => {
                    before = Some(first);
                    rest = &rest[1..];
                    continue;
                }
            },
            ';' | '&' | '|' | '(' | ')' => &rest[..1],
            _ if first.is_whitespace() => &rest[..first.len_utf8()],
            _ => {
                let ends = |letter: char| letter.is_whitespace() || ";&|()\"'".contains(letter);
                &rest[..rest.find(ends).unwrap_or(rest.len())]
            }
        };
        rest = &rest[token.len()..];
        before = token.chars().next_back();
        match first {
            ';' | '&' | '|' | '(' | ')' | '\n' => {
                command(&mut words, &mut all);
                open = false;
            }
            '#' if starts => open = false,
            _ if first.is_whitespace() => open = false,
            // What follows `<<` is text, and where it ends is the shell's to say.
            _ if !matches!(first, '"' | '\'') && token.replace("<<<", "").contains("<<") => break,
            _ if open => {
                if let Some(word) = words.last_mut() {
                    word.push_str(token);
                }
            }
            _ => {
                words.push(token.to_owned());
                open = true;
            }
        }
    }
    command(&mut words, &mut all);
    all
}

/// Takes the words of one command and adds what its `cd` is given.
fn command(words: &mut Vec<String>, all: &mut Vec<String>) {
    let words = std::mem::take(words);
    let Some((program, given)) = words.split_first() else {
        return;
    };
    let is_option = |word: &String| {
        word.strip_prefix('-').is_some_and(|rest| {
            !rest.is_empty() && rest.chars().all(|letter| "LPe@".contains(letter))
        })
    };
    if program == "cd" {
        let mut given = given.iter().skip_while(|word| is_option(word)).peekable();
        given.next_if(|word| *word == "--");
        match given.next().map(String::as_str) {
            Some("-") => {}
            operand => all.push(operand.unwrap_or("~").to_owned()),
        }
        return;
    }
    if !matches!(
        name(program),
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "mksh" | "ash"
    ) {
        return;
    }
    // `-o` takes a word of its own, which would put the script further back.
    let runs = |word: &String| {
        word.strip_prefix('-').is_some_and(|rest| {
            rest.contains('c')
                && rest
                    .chars()
                    .all(|letter| letter.is_ascii_alphabetic() && !matches!(letter, 'o' | 'O'))
        })
    };
    let options = given.iter().take_while(|word| *word != "--");
    let Some(at) = options.into_iter().position(runs) else {
        return;
    };
    let mut script = given[at + 1..].iter().peekable();
    script.next_if(|word| *word == "--");
    let Some(script) = script.next() else { return };
    for quote in ['"', '\''] {
        let inner = script
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote));
        if let Some(inner) = inner {
            all.append(&mut operands(inner));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn found(root: &str, files: &[&str]) -> Found {
        Found {
            root: root.to_owned(),
            files: files.iter().map(|file| (*file).to_owned()).collect(),
        }
    }

    #[test]
    fn a_shortened_path_means_the_one_file_that_ends_like_it() {
        let acme = found(
            "/home/user/acme",
            &[
                "packages/server/src/cloud/http.test.ts",
                "packages/server/src/cloud/http.ts",
                "packages/web/src/api/http.ts",
                "packages/server/src/index.ts",
                "packages/web/src/index.ts",
            ],
        );
        for (path, file) in [
            ("cloud/http.ts", Some("packages/server/src/cloud/http.ts")),
            (
                "acme/packages/web/src/index.ts",
                Some("packages/web/src/index.ts"),
            ),
            ("src/index.ts", None),
            ("ud/http.ts", None),
            // A name alone means the first the search gave.
            ("http.ts", Some("packages/server/src/cloud/http.ts")),
            (
                "HTTP.TEST.ts",
                Some("packages/server/src/cloud/http.test.ts"),
            ),
            ("INDEX.ts", None),
        ] {
            assert_eq!(pick(path, &acme), file, "{path}");
        }
        for path in [
            "/etc/hosts",
            "./src/index.ts",
            "~/a.ts",
            "C:\\a.ts",
            "src/",
            " ",
        ] {
            assert_eq!(query(path, &acme.root), None, "{path}");
        }
        assert_eq!(
            query("acme/src/a.ts", &acme.root).as_deref(),
            Some("src/a.ts")
        );
        assert_eq!(
            query("Acme/src/a.ts", "C:\\acme").as_deref(),
            Some("src/a.ts")
        );
        assert_eq!(query("acme", &acme.root).as_deref(), Some("acme"));
    }

    #[test]
    fn a_file_of_another_project_is_found_and_other_capitals_come_last() {
        let categories = found("/home/user/app-b", &["src/api/rules/categories.ts"]);
        assert_eq!(
            pick_everywhere(
                "rules/categories.ts",
                &[found("/home/user/app-c", &[]), categories]
            )
            .as_deref(),
            Some("/home/user/app-b/src/api/rules/categories.ts")
        );
        let chat = found("C:\\chat", &["src/components/button.tsx"]);
        let app = found("C:\\app", &["src/components/Button.tsx"]);
        let link = "components/Button.tsx";
        let whole = Some("C:\\app\\src\\components\\Button.tsx");
        assert_eq!(pick(link, &chat), None);
        assert_eq!(
            pick_everywhere(link, &[chat.clone(), app.clone()]).as_deref(),
            whole
        );
        assert_eq!(
            pick_any_case(link, std::slice::from_ref(&chat)).as_deref(),
            Some("C:\\chat\\src\\components\\button.tsx")
        );
        assert_eq!(
            pick_any_case(
                "Components\\BUTTON.tsx",
                &[found("C:\\empty", &[]), app.clone()]
            )
            .as_deref(),
            whole
        );
        let two = found(
            "C:\\chat",
            &["src/components/button.tsx", "old/Components/button.tsx"],
        );
        assert_eq!(pick_any_case(link, &[two]), None);
        assert_eq!(
            pick_any_case(
                link,
                &[found("/home/user/chat", &["src/components/button.tsx"])]
            ),
            None
        );
        // The same file seen from a project and from a folder in it is one, two of a name are not.
        let inner = found("C:\\app\\src", &["components/Button.tsx"]);
        assert_eq!(
            pick_everywhere("Button.tsx", &[inner, app.clone()]).as_deref(),
            whole
        );
        assert_eq!(pick_everywhere("Button.tsx", &[chat, app]), None);
    }

    #[test]
    fn the_folders_of_commands_are_known_the_latest_first() {
        let from = |root: &str, commands: &[&str]| gone_to(commands.iter().rev().copied(), root);
        let home = "/home/user/project";
        assert_eq!(
            from(
                home,
                &[
                    "cd /work/repo-c && cd /work/repo-b && git diff",
                    "git status",
                    "/bin/zsh -lc \"cd '/work/my repo'; ls\"",
                    "bash -ce \"cd /work/repo-d && ls\"",
                    "sh -cl -- \"cd /work/repo-e && ls\"",
                    "bash -- -ce \"cd /work/after-the-options\"",
                    "bash -co \"cd /work/with-o\"",
                    "cd -P /work/repo-a # not this; cd /work/comment",
                    "cat <<< \"text\"; cd /work/repo-c\npwd",
                    "cd ~/repo-f:1-2 && cd '~/quoted' && cd ~other/repo",
                    "cat << END\ncd /work/text\nEND",
                    "echo it's; cd $HOME/x; cd //server/share; cd relative",
                ]
            ),
            [
                "/home/user/repo-f:1-2",
                "/work/repo-c",
                "/work/repo-a",
                "/work/repo-e",
                "/work/repo-d",
                "/work/my repo",
                "/work/repo-b",
            ]
        );
        assert_eq!(
            from(home, &["cd /work/repo && cd && pwd"]),
            ["/home/user", "/work/repo"]
        );
        assert_eq!(from(home, &["cd /tmp && cd --"]), ["/home/user", "/tmp"]);
        assert!(from(home, &["cd -", "cd -- -"]).is_empty());
        assert_eq!(from(home, &["cd ~ && cd ~\\ignored"]), ["/home/user"]);
        assert_eq!(
            from("C:\\Users\\me\\project", &["cd ~; cd ~\\repo"]),
            ["C:\\Users\\me\\repo", "C:\\Users\\me"]
        );
    }
}
