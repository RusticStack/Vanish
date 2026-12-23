//! How names are sorted: as people read them, folders in front.

use std::cmp::Ordering;
use std::iter::Peekable;
use std::str::Chars;

/// Compares two names without regard to case, numbers by their value: `a2` before `a10`.
/// Names that only differ in case or leading zeros keep a fixed order.
#[must_use]
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let order = match (left.peek().copied(), right.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x, y) = (digits(&mut left), digits(&mut right));
                x.len().cmp(&y.len()).then_with(|| x.cmp(&y))
            }
            (Some(x), Some(y)) => {
                left.next();
                right.next();
                x.to_lowercase().cmp(y.to_lowercase())
            }
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// The next run of digits, without leading zeros.
fn digits(chars: &mut Peekable<Chars<'_>>) -> String {
    let mut run = String::new();
    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
        if !run.is_empty() || digit != '0' {
            run.push(digit);
        }
    }
    run
}

/// Compares the paths of two files as a tree lists them: part by part, folders in front.
#[must_use]
pub fn files(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a, b);
    loop {
        let (x, y) = (left.split_once('/'), right.split_once('/'));
        let order = match (x, y) {
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => return natural(left, right),
            (Some((x, _)), Some((y, _))) => natural(x, y),
        };
        if order != Ordering::Equal {
            return order;
        }
        if let (Some((_, x)), Some((_, y))) = (x, y) {
            (left, right) = (x, y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_count_and_case_does_not() {
        let mut names = ["b.rs", "a10", "A2", "a02", "a1b", "a1", "B.rs", ""];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["", "a1", "a1b", "A2", "a02", "a10", "B.rs", "b.rs"]);
    }

    #[test]
    fn a_folder_stays_together() {
        let mut all = [
            "src/b.rs",
            "src-old/a.rs",
            "src/a/z.rs",
            "README.md",
            "src/a.rs",
        ];
        all.sort_by(|a, b| files(a, b));
        assert_eq!(
            all,
            [
                "src/a/z.rs",
                "src/a.rs",
                "src/b.rs",
                "src-old/a.rs",
                "README.md"
            ]
        );
    }
}
