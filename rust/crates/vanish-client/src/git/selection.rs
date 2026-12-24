//! Which files go into a commit. What is kept is what was taken out, so a file that changes
//! while the dialog is open is part of the commit.

use std::collections::BTreeSet;

use super::status::ChangedFile;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    out: BTreeSet<String>,
    /// The branch it was made on.
    branch: Option<String>,
}

impl Selection {
    /// Another branch has other files: the choice starts over.
    pub fn on(&mut self, branch: Option<&str>) {
        if self.branch.as_deref() != branch {
            self.out.clear();
            self.branch = branch.map(Into::into);
        }
    }

    #[must_use]
    pub fn has(&self, path: &str) -> bool {
        !self.out.contains(path)
    }

    pub fn toggle(&mut self, path: &str) {
        if !self.out.remove(path) {
            self.out.insert(path.into());
        }
    }

    /// All files, or none when all are chosen.
    pub fn toggle_all(&mut self, files: &[ChangedFile]) {
        if files.iter().all(|file| self.has(&file.path)) {
            self.out = files.iter().map(|file| file.path.clone()).collect();
        } else {
            self.out.clear();
        }
    }

    pub fn clear(&mut self) {
        self.out.clear();
    }

    /// How many are chosen, and their lines.
    #[must_use]
    pub fn sum(&self, files: &[ChangedFile]) -> (usize, u64, u64) {
        files
            .iter()
            .filter(|file| self.has(&file.path))
            .fold((0, 0, 0), |sum, file| {
                (sum.0 + 1, sum.1 + file.insertions, sum.2 + file.deletions)
            })
    }

    /// The paths to commit. None: all of them, which also takes what changes in the meantime.
    #[must_use]
    pub fn paths(&self, files: &[ChangedFile]) -> Option<Vec<String>> {
        if files.iter().all(|file| self.has(&file.path)) {
            return None;
        }
        let chosen = files.iter().filter(|file| self.has(&file.path));
        Some(chosen.map(|file| file.path.clone()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> Vec<ChangedFile> {
        let file = |path: &&str| ChangedFile {
            path: (*path).into(),
            insertions: 2,
            deletions: 1,
        };
        paths.iter().map(file).collect()
    }

    #[test]
    fn everything_is_in_until_it_is_taken_out() {
        let mut files = files(&["a", "b"]);
        let mut choice = Selection::default();
        assert_eq!(choice.paths(&files), None);
        choice.toggle("a");
        assert_eq!(choice.paths(&files).unwrap(), ["b"]);
        assert_eq!(choice.sum(&files), (1, 2, 1));
        files.push(ChangedFile {
            path: "new".into(),
            ..ChangedFile::default()
        });
        assert_eq!(choice.paths(&files).unwrap(), ["b", "new"]);
        choice.toggle("a");
        assert_eq!(choice.paths(&files), None);
    }

    #[test]
    fn all_and_none_take_turns() {
        let files = files(&["a", "b"]);
        let mut choice = Selection::default();
        choice.toggle("a");
        choice.toggle_all(&files);
        assert_eq!(choice.sum(&files).0, 2);
        choice.toggle_all(&files);
        assert_eq!(choice.sum(&files).0, 0);
        assert_eq!(choice.paths(&files).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn another_branch_starts_over() {
        let mut choice = Selection::default();
        choice.on(Some("main"));
        choice.toggle("a");
        choice.on(Some("main"));
        assert!(!choice.has("a"));
        choice.on(Some("next"));
        assert!(choice.has("a"));
    }
}
