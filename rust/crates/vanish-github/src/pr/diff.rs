//! Cutting one file out of a unified diff.

use vanish_git::unquote_git_path;

const ENTRY: &str = "diff --git ";

fn side(token: &str, prefix: &str) -> String {
    let path = unquote_git_path(token);
    path.strip_prefix(prefix).map(str::to_owned).unwrap_or(path)
}

/// The paths named by the text after `diff --git `.
fn header_paths(rest: &str) -> Option<String> {
    if let Some(start) = rest.find("\"b/").or_else(|| {
        rest.ends_with('"')
            .then(|| rest.find(" \"").map(|at| at + 1))
            .flatten()
    }) {
        return Some(side(&rest[start..], "b/"));
    }
    let rest = rest.strip_prefix("a/")?;
    let splits: Vec<usize> = rest.match_indices(" b/").map(|(at, _)| at).collect();
    let chosen = splits
        .iter()
        .find(|at| rest[..**at] == rest[**at + 3..])
        .or_else(|| (splits.len() == 1).then(|| &splits[0]))?;
    Some(rest[chosen + 3..].to_owned())
}

/// The path a diff section is about: the new name, or the old one of a deleted file.
fn section_path(section: &str) -> Option<String> {
    let mut lines = section.split('\n');
    let mut new = header_paths(lines.next()?.strip_prefix(ENTRY)?);
    let mut old = None;
    for line in lines {
        if line.starts_with("@@") {
            break;
        }
        if let Some(path) = line
            .strip_prefix("rename to ")
            .or_else(|| line.strip_prefix("copy to "))
        {
            new = Some(unquote_git_path(path));
        } else if let Some(path) = line.strip_prefix("+++ ") {
            let path = path.split('\t').next().unwrap_or(path);
            new = (path != "/dev/null").then(|| side(path, "b/"));
        } else if let Some(path) = line.strip_prefix("--- ") {
            let path = path.split('\t').next().unwrap_or(path);
            old = (path != "/dev/null").then(|| side(path, "a/"));
        }
    }
    new.or(old)
}

pub fn file_section<'a>(patch: &'a str, path: &str) -> Option<&'a str> {
    let mut start = if patch.starts_with(ENTRY) {
        Some(0)
    } else {
        next_entry(patch, 0)
    };
    while let Some(at) = start {
        let end = next_entry(patch, at);
        let section = &patch[at..end.unwrap_or(patch.len())];
        if section_path(section).as_deref() == Some(path) {
            return Some(section);
        }
        start = end;
    }
    None
}

fn next_entry(patch: &str, from: usize) -> Option<usize> {
    patch[from..].find("\ndiff --git ").map(|at| from + at + 1)
}

fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Cuts hunk lines past `max` and says how much was cut; headers stay whole.
pub fn truncate_long_lines(patch: &str, max: usize) -> String {
    let mut in_body = false;
    let mut out = String::with_capacity(patch.len().min(1 << 20));
    for (index, line) in patch.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if line.starts_with(ENTRY) {
            in_body = false;
        } else if line.starts_with("@@") {
            in_body = true;
        }
        let content = line.strip_suffix('\r').unwrap_or(line);
        match content.char_indices().nth(max + 1).filter(|_| in_body) {
            None => out.push_str(line),
            Some((end, _)) => {
                out.push_str(&content[..end]);
                out.push_str(" …[");
                out.push_str(&grouped(content[end..].chars().count()));
                out.push_str(" more characters]");
                out.push_str(&line[content.len()..]);
            }
        }
    }
    out
}
