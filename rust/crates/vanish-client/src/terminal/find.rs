//! Matches of a search over a terminal's rows.

use regex::{Regex, RegexBuilder};

use super::screen::Spot;

/// Matches kept; the oldest ones beyond are not counted.
const MOST: usize = 10_000;

/// The text as typed, in any case.
pub(super) fn pattern(query: &str) -> Option<Regex> {
    RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
        .ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Found {
    pub from: Spot,
    pub to: Spot,
}

impl Found {
    /// The cells it covers in each row.
    pub fn rows(self, cols: usize) -> impl Iterator<Item = (u64, usize, usize)> {
        (self.from.row..=self.to.row).map(move |row| {
            let from = if row == self.from.row {
                self.from.column
            } else {
                0
            };
            let to = if row == self.to.row {
                self.to.column
            } else {
                cols
            };
            (row, from, to)
        })
    }
}

/// Newest first.
#[derive(Debug, Default)]
pub(super) struct Matches {
    found: Vec<Found>,
    more: bool,
}

impl Matches {
    /// Adds the matches of a line older than those before. False once there are enough.
    pub fn add_line(&mut self, found: impl Iterator<Item = Found>) -> bool {
        let start = self.found.len();
        self.found.extend(found);
        self.found[start..].reverse();
        self.more = self.found.len() > MOST;
        self.found.truncate(MOST);
        !self.more
    }

    pub fn len(&self) -> usize {
        self.found.len()
    }

    pub fn more(&self) -> bool {
        self.more
    }

    pub fn get(&self, index: usize) -> Option<Found> {
        self.found.get(index).copied()
    }

    /// The match at `spot`, or the next older one, or the oldest.
    pub fn nearest(&self, spot: Spot) -> usize {
        self.found
            .partition_point(|found| found.from > spot)
            .min(self.found.len().saturating_sub(1))
    }

    /// The matches that touch rows `from` up to `to`, with their index.
    pub fn within(&self, from: u64, to: u64) -> impl Iterator<Item = (usize, Found)> {
        let start = self.found.partition_point(|found| found.from.row >= to);
        self.found[start..]
            .iter()
            .take_while(move |found| found.to.row >= from)
            .enumerate()
            .map(move |(offset, found)| (start + offset, *found))
    }
}
