//! Literal regular expressions, compiled on first use.

use std::sync::LazyLock;

use regex::Regex;

/// A pattern written in this crate. A test compiles every one of them.
pub(crate) type Pattern = LazyLock<Option<Regex>>;

pub(crate) trait Matches {
    fn hits(&self, text: &str) -> bool;
}

impl Matches for Pattern {
    fn hits(&self, text: &str) -> bool {
        self.as_ref().is_some_and(|regex| regex.is_match(text))
    }
}

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: crate::re::Pattern =
            std::sync::LazyLock::new(|| regex::Regex::new($pattern).ok());
    };
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// The raw string literal at the start of `text`.
    fn literal(text: &str) -> Option<&str> {
        let rest = text.trim_start().strip_prefix('r')?;
        let hashes = rest.len() - rest.trim_start_matches('#').len();
        let body = rest[hashes..].strip_prefix('"')?;
        let end = body.find(&format!("\"{}", "#".repeat(hashes)))?;
        Some(&body[..end])
    }

    fn check(folder: &Path, seen: &mut usize) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check(&path, seen);
                continue;
            }
            if path.ends_with("re.rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path)
                .unwrap()
                .replace("\r\n", "\n");
            for call in source.split("\nre!(").skip(1) {
                let (name, rest) = call.split_once(',').unwrap();
                let pattern = literal(rest)
                    .unwrap_or_else(|| panic!("{}: {name} is not a raw literal", path.display()));
                regex::Regex::new(pattern)
                    .unwrap_or_else(|error| panic!("{}: {name}: {error}", path.display()));
                *seen += 1;
            }
        }
    }

    #[test]
    fn every_pattern_compiles() {
        let mut seen = 0;
        check(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut seen,
        );
        assert!(seen > 50, "found only {seen} patterns");
    }
}
