//! Parsing of `status --porcelain=2 -z` and `diff-index --numstat -z`.

use crate::binary_format::is_binary_format;

/// One `--numstat` record; a renamed file is listed under its new path.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Stat<'a> {
    pub path: &'a str,
    pub insertions: u64,
    pub deletions: u64,
}

pub(super) fn parse_numstat(output: &str) -> Vec<Stat<'_>> {
    let mut fields = output.split('\0');
    let mut stats = Vec::new();
    while let Some(field) = fields.next() {
        let mut parts = field.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(rest)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let count = |text: &str| {
            text == "-" || (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        };
        if !count(added) || !count(deleted) {
            continue;
        }
        // A rename leaves the path empty and names the old and new path after it.
        let path = if rest.is_empty() {
            let _previous = fields.next();
            let Some(path) = fields.next() else { break };
            path
        } else {
            rest
        };
        // Formats that are binary whatever their first bytes look like never get a line count.
        let binary = added == "-" || is_binary_format(path);
        let number = |text: &str| if binary { 0 } else { text.parse().unwrap_or(0) };
        stats.push(Stat {
            path,
            insertions: number(added),
            deletions: number(deleted),
        });
    }
    stats
}

/// The path of a status record; it follows a fixed number of fields and may hold spaces.
pub(super) fn record_path(record: &str) -> Option<&str> {
    let fields = match record.chars().next()? {
        '1' => 8,
        '2' => 9,
        'u' => 10,
        '?' | '!' => 1,
        _ => return None,
    };
    record
        .splitn(fields + 1, ' ')
        .nth(fields)
        .filter(|path| !path.is_empty())
}

/// `+<ahead> -<behind>`, zero for anything else.
pub(super) fn parse_ahead_behind(value: &str) -> (u64, u64) {
    let parsed = value
        .strip_prefix('+')
        .and_then(|rest| rest.split_once(" -"))
        .and_then(|(ahead, behind)| Some((ahead.trim_end().parse().ok()?, behind.parse().ok()?)));
    parsed.unwrap_or((0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_counts_renames_under_the_new_path_and_no_lines_for_binary_formats() {
        let output = "1\t2\ta b.txt\x000\t0\t\x00old\x00new name\x00-\t-\tpic\x003\t1\tdoc.pdf\x00";
        let stats = parse_numstat(output);
        let rows: Vec<_> = stats
            .iter()
            .map(|s| (s.path, s.insertions, s.deletions))
            .collect();
        assert_eq!(
            rows,
            [
                ("a b.txt", 1, 2),
                ("new name", 0, 0),
                ("pic", 0, 0),
                ("doc.pdf", 0, 0)
            ]
        );
    }

    #[test]
    fn record_paths_keep_their_spaces() {
        assert_eq!(record_path("? a  b "), Some("a  b "));
        assert_eq!(
            record_path("1 .M N... 100644 100644 100644 aaaa bbbb dir/a file"),
            Some("dir/a file")
        );
        assert_eq!(record_path("# branch.head main"), None);
    }
}
