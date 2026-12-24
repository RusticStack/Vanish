//! The arguments that open a file at a position, per editor.

use std::path::Path;

use vanish_contracts::LaunchEditorInputPosition;

use super::table::Style;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Positioned {
    path: String,
    line: u64,
    column: Option<u64>,
}

impl Positioned {
    fn joined(&self) -> String {
        match self.column {
            Some(column) => format!("{}:{}:{column}", self.path, self.line),
            None => format!("{}:{}", self.path, self.line),
        }
    }
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Splits `path:line` and `path:line:column`.
pub(crate) fn split_position(target: &str) -> Option<Positioned> {
    fn number(text: &str) -> Option<(&str, u64)> {
        let (rest, digits) = text.rsplit_once(':')?;
        is_digits(digits).then(|| Some((rest, digits.parse().ok()?)))?
    }
    let (rest, last) = number(target)?;
    let (path, line, column) = match number(rest) {
        Some((path, line)) => (path, line, Some(last)),
        None => (rest, last, None),
    };
    (!path.is_empty()).then(|| Positioned {
        path: path.to_owned(),
        line,
        column,
    })
}

/// The path of a target whose position is only a suffix.
pub(crate) fn without_position(target: &str) -> Option<String> {
    split_position(target).map(|positioned| positioned.path)
}

/// VS Code splits every numeric colon segment, also one inside the file name, and reads a blank
/// one as zero.
fn has_numeric_segment(target: &str) -> bool {
    target.split(':').any(|segment| {
        let segment = segment.trim();
        let starts = segment.starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c));
        segment.is_empty() || starts && segment.parse::<f64>().is_ok()
    })
}

/// Zed takes an existing path before a position, so a target that can be read both ways must go
/// without one.
pub(crate) fn zed_would_misread(target: &str, position: &LaunchEditorInputPosition) -> bool {
    let Some(line) = position.line else {
        return false;
    };
    let positioned = Positioned {
        path: target.to_owned(),
        line,
        column: position.column.filter(|column| *column > 0),
    };
    target.split(':').skip(1).any(is_digits)
        || may_exist(&positioned.joined())
}

/// `position` is the one the client sent. Without it, a `:line:column` suffix of the target counts.
pub(crate) fn arguments(
    style: Style,
    target: &str,
    is_folder: bool,
    project_root: Option<&str>,
    position: Option<&LaunchEditorInputPosition>,
) -> Vec<String> {
    let positioned = match position {
        None => split_position(target),
        Some(position) => position.line.map(|line| Positioned {
            path: target.to_owned(),
            line,
            column: position.column,
        }),
    };
    let target = target.to_owned();
    match (style, positioned) {
        // An existing folder wins over a position: `build:2026` is a legal folder name. Without
        // a window flag, VS Code may replace the window that was used last.
        (Style::Goto, _) if is_folder => vec!["--new-window".to_owned(), target],
        (Style::Goto, _) if position.is_some() && has_numeric_segment(&target) => vec![target],
        (Style::Goto, Some(positioned)) => vec!["--goto".to_owned(), positioned.joined()],
        (Style::DirectPath, Some(positioned)) => vec![positioned.joined()],
        (Style::JetBrains, Some(positioned)) => {
            // Only with a position: a folder target would open the root as a second project.
            let mut args: Vec<String> = project_root.map(str::to_owned).into_iter().collect();
            args.extend(["--line".to_owned(), positioned.line.to_string()]);
            if let Some(column) = positioned.column {
                // JetBrains counts columns from 0.
                args.extend(["--column".to_owned(), column.saturating_sub(1).to_string()]);
            }
            args.push(positioned.path);
            args
        }
        _ => vec![target],
    }
}

/// `true` also when the file system does not say.
pub(super) fn may_exist(path: &str) -> bool {
    /// What Windows answers to a name such as `a.js:12:3`, which no file can have.
    const ERROR_INVALID_NAME: i32 = 123;
    Path::new(path).try_exists().unwrap_or_else(|error| {
        !(cfg!(windows) && error.raw_os_error() == Some(ERROR_INVALID_NAME))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: Option<u64>, column: Option<u64>) -> LaunchEditorInputPosition {
        LaunchEditorInputPosition { line, column }
    }

    #[test]
    fn each_editor_gets_the_position_in_its_own_form() {
        let args = |style, target, position: Option<&_>| {
            arguments(style, target, false, Some("/repo"), position)
        };
        let position = at(Some(12), Some(4));
        assert_eq!(
            args(Style::Goto, "/repo/a.ts:12:4", None),
            ["--goto", "/repo/a.ts:12:4"]
        );
        assert_eq!(
            args(Style::Goto, "C:\\repo\\a.ts", Some(&position)),
            ["--goto", "C:\\repo\\a.ts:12:4"]
        );
        assert_eq!(
            args(Style::DirectPath, "/repo/a.ts:12", None),
            ["/repo/a.ts:12"]
        );
        assert_eq!(
            args(Style::JetBrains, "/repo/a.ts", Some(&position)),
            ["/repo", "--line", "12", "--column", "3", "/repo/a.ts"]
        );
        assert_eq!(
            args(Style::JetBrains, "/repo/a.ts:12:0", None),
            ["/repo", "--line", "12", "--column", "0", "/repo/a.ts"]
        );
        assert_eq!(args(Style::JetBrains, "/repo", None), ["/repo"]);
    }

    #[test]
    fn a_name_that_looks_like_a_position_opens_as_a_name() {
        let position = at(Some(3), None);
        let nowhere = at(None, None);
        let goto =
            |target, folder, position| arguments(Style::Goto, target, folder, None, position);
        assert_eq!(
            goto("/tmp/build:2026", true, None),
            ["--new-window", "/tmp/build:2026"]
        );
        for name in ["/tmp/a:12", "/tmp/a:1e3:b", "/tmp/a::b"] {
            assert_eq!(goto(name, false, Some(&position)), [name]);
        }
        assert_eq!(goto("/tmp/a.ts", false, Some(&nowhere)), ["/tmp/a.ts"]);
        assert_eq!(goto(":12", false, None), [":12"]);

        assert!(zed_would_misread("/tmp/a:12", &position));
        assert!(!zed_would_misread("C:/no/such/file.ts", &position));
        assert!(!zed_would_misread("/tmp/a:12", &at(None, None)));
    }
}
