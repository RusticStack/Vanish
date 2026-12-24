//! The state of one folder, put together from what the server sends in parts.

/// A file that differs from the last commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub insertions: u64,
    pub deletions: u64,
}

/// How far a branch is from the one it will be merged into.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Against {
    /// None: there is no other branch. New files are counted here all the same.
    pub base: Option<String>,
    pub insertions: u64,
    pub deletions: u64,
}

/// What can be read in the folder itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Local {
    pub repository: bool,
    /// The top of the repository the folder lies in.
    pub root: Option<String>,
    /// It has an "origin" remote.
    pub origin: bool,
    pub is_default: bool,
    /// None: no branch is checked out.
    pub branch: Option<String>,
    /// Something is not committed.
    pub changed: bool,
    /// Empty when the subscription leaves the files out.
    pub files: Vec<ChangedFile>,
    pub insertions: u64,
    pub deletions: u64,
    pub against: Option<Against>,
}

/// What needs the remote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Remote {
    pub upstream: bool,
    pub ahead: u64,
    pub behind: u64,
    /// Grows when a branch was made, moved or deleted.
    pub refs_revision: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub local: Local,
    pub remote: Remote,
}

/// One message of the status stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusEvent {
    All(Local, Option<Remote>),
    Local(Local),
    Remote(Option<Remote>),
}

impl Status {
    /// The state after a message. A part that did not come stays.
    #[must_use]
    pub fn after(before: Option<Self>, event: StatusEvent) -> Self {
        let before = before.unwrap_or_else(|| Self {
            local: Local {
                repository: true,
                ..Local::default()
            },
            remote: Remote::default(),
        });
        match event {
            StatusEvent::All(local, remote) => Self {
                local,
                remote: remote.unwrap_or_default(),
            },
            StatusEvent::Local(local) => Self { local, ..before },
            StatusEvent::Remote(remote) => Self {
                remote: remote.unwrap_or_default(),
                ..before
            },
        }
    }

    #[must_use]
    pub fn detached(&self) -> bool {
        self.local.repository && self.local.branch.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(branch: &str) -> Local {
        Local {
            repository: true,
            branch: Some(branch.into()),
            ..Local::default()
        }
    }

    #[test]
    fn a_part_that_did_not_come_stays() {
        let behind = Remote {
            upstream: true,
            behind: 2,
            ..Remote::default()
        };
        let first = Status::after(None, StatusEvent::All(on("main"), Some(behind.clone())));
        let next = Status::after(Some(first), StatusEvent::Local(on("next")));
        assert_eq!(next.local.branch.as_deref(), Some("next"));
        assert_eq!(next.remote, behind);
        let last = Status::after(Some(next), StatusEvent::Remote(None));
        assert_eq!(last.remote, Remote::default());
        assert_eq!(last.local.branch.as_deref(), Some("next"));
    }
}
