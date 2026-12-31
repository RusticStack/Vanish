//! Keyboard destinations in the same order as the rows the sidebar shows.

use super::{FoldKind, List, Row, RowBody};

impl Row {
    /// The one row the shortcut for the next thread starts at. A workspace can be open too.
    #[must_use]
    pub fn open_chat(&self) -> bool {
        match &self.body {
            RowBody::Thread(thread) => thread.open,
            RowBody::Draft(draft) => draft.open,
            _ => false,
        }
    }

    fn destination(&self) -> bool {
        matches!(self.body, RowBody::Thread(_) | RowBody::Draft(_))
    }

    fn focusable(&self) -> bool {
        !matches!(self.body, RowBody::Divider | RowBody::Projects)
    }

    fn lists(&self, row: &Self) -> bool {
        use RowBody::{Fold, Folder, Group, Shelf, Thread, Workspace};

        match (&self.body, &row.body) {
            (Folder(_) | Shelf(_), _) => true,
            (Fold(fold), Workspace(_)) => row.depth == 2 && fold.kind == FoldKind::Children,
            (_, Workspace(_)) => false,
            (Workspace(_), Fold(fold)) => fold.kind == FoldKind::Agents || self.depth == 1,
            (_, Fold(_)) => false,
            (Group(group), Thread(thread)) => thread.group.as_ref() == Some(&group.group),
            (Workspace(_) | Fold(_), _) => true,
            _ => false,
        }
    }
}

impl List {
    /// A numbered shortcut goes to a thread or draft.
    #[must_use]
    pub fn jump(&self, number: u8) -> Option<&Row> {
        self.rows.iter().find(|row| row.jump == Some(number))
    }

    /// The next or previous thread or draft, wrapping at either end.
    #[must_use]
    pub fn step(&self, open: Option<usize>, previous: bool) -> Option<&Row> {
        let open = open.filter(|at| *at < self.rows.len());
        let split = open.map_or(0, |at| if previous { at } else { at + 1 });
        let (before, after) = self.rows.split_at(split);
        let mut rows = after.iter().chain(before).filter(|row| row.destination());
        if previous {
            rows.next_back()
        } else {
            rows.next()
        }
    }

    /// The focus starts at one end when there is no starting row. It stops at the other end.
    #[must_use]
    pub fn adjacent(&self, from: Option<usize>, previous: bool) -> Option<&Row> {
        let from = from.filter(|at| *at < self.rows.len());
        let next = if previous {
            self.rows[..from.unwrap_or(self.rows.len())]
                .iter()
                .rfind(|row| row.focusable())
        } else {
            self.rows[from.map_or(0, |at| at + 1)..]
                .iter()
                .find(|row| row.focusable())
        };
        next.or_else(|| from.map(|at| &self.rows[at]).filter(|row| row.focusable()))
    }

    /// The closest heading that lists this row.
    #[must_use]
    pub fn parent(&self, at: usize) -> Option<&Row> {
        let row = self.rows.get(at)?;
        if matches!(row.body, RowBody::Folder(_) | RowBody::Shelf(_)) {
            return None;
        }
        self.rows[..at].iter().rfind(|above| above.lists(row))
    }

    /// Threads between two selected rows, in list order. A lost anchor selects just the end.
    pub fn thread_range(&self, from: Option<usize>, to: usize) -> impl Iterator<Item = &Row> {
        let is_thread = |row: &Row| matches!(row.body, RowBody::Thread(_));
        let thread = |at| self.rows.get(at).is_some_and(is_thread);
        let from = from.filter(|&at| thread(at)).unwrap_or(to);
        let rows = if thread(to) {
            &self.rows[from.min(to)..=from.max(to)]
        } else {
            &[]
        };
        rows.iter().filter(move |row| is_thread(row))
    }
}
