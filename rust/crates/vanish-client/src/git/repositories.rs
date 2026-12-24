//! The repositories of a project that has several: which a chat shows, which it can still add,
//! and which a new worktree gets.

use super::worktree::{below, same, within};

/// A folder the project tracks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tracked {
    pub name: String,
    pub path: String,
    /// It is a Git repository.
    pub git: bool,
    /// Without a commit there is nothing to make a worktree from.
    pub empty: bool,
}

impl Tracked {
    /// Where it lies in the project, when its name does not say that already.
    #[must_use]
    pub fn place(&self, project: &str) -> Option<String> {
        below(project, &self.path).filter(|place| *place != self.name)
    }
}

/// A repository of a chat's own folder, with the worktree made of it there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub path: String,
    pub worktree: String,
}

/// The folder a chat has of its own when its project has several repositories.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnFolder {
    pub root: String,
    pub project_root: String,
    /// The project's own directory in it is a worktree too. A plain one can lie inside a
    /// repository of somebody else, so it gets no Git.
    pub project: bool,
    pub members: Vec<Member>,
}

/// A repository the chat changed. `folder` is where it was changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Touched {
    pub name: String,
    pub path: String,
    pub folder: String,
}

/// A repository shown with a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub name: String,
    pub path: String,
    /// Where Git runs for it.
    pub folder: String,
    /// The user put it there and can take it away.
    pub pinned: bool,
}

/// What decides about the repositories of a chat.
#[derive(Debug, Clone, Copy, Default)]
pub struct Reach<'a> {
    pub tracked: &'a [Tracked],
    /// The last changed first.
    pub touched: &'a [Touched],
    pub pinned: &'a [String],
    /// Where the chat works. It has its own Git controls.
    pub folder: Option<&'a str>,
    pub own: Option<&'a OwnFolder>,
    /// False for a chat in a worktree of one repository: the others are out of its reach.
    pub in_place: bool,
}

impl Reach<'_> {
    /// Pinned ones first, then those the chat changed. A chat with a folder of its own shows
    /// what is in it instead, changed or not, and nothing outside: that is somebody else's.
    #[must_use]
    pub fn shown(&self) -> Vec<Shown> {
        if let Some(own) = self.own {
            return self.of_own_folder(own);
        }
        let mut shown: Vec<Shown> = Vec::new();
        let mut add = |item: Shown| {
            let here = self.folder.is_some_and(|folder| same(folder, &item.path));
            if !here && !shown.iter().any(|other| same(&other.path, &item.path)) {
                shown.push(item);
            }
        };
        if self.in_place {
            for path in self.pinned {
                if let Some(tracked) = self.tracked.iter().find(|item| same(&item.path, path)) {
                    add(Shown {
                        name: tracked.name.clone(),
                        path: tracked.path.clone(),
                        folder: tracked.path.clone(),
                        pinned: true,
                    });
                }
            }
        }
        for item in self.touched {
            add(Shown {
                name: item.name.clone(),
                path: item.path.clone(),
                folder: item.folder.clone(),
                pinned: false,
            });
        }
        shown
    }

    fn of_own_folder(&self, own: &OwnFolder) -> Vec<Shown> {
        let of = |member: &Member| Shown {
            name: member.name.clone(),
            path: member.path.clone(),
            folder: member.worktree.clone(),
            pinned: false,
        };
        let member = |path: &str| own.members.iter().find(|item| same(&item.path, path));
        let touched = |path: &str| self.touched.iter().any(|item| same(&item.path, path));
        let mut shown: Vec<_> = self
            .touched
            .iter()
            .filter_map(|item| member(&item.path))
            .map(of)
            .collect();
        shown.extend(
            own.members
                .iter()
                .filter(|item| !touched(&item.path))
                .map(of),
        );
        // Such as a submodule of one of them.
        shown.extend(
            self.touched
                .iter()
                .filter(|item| member(&item.path).is_none() && within(&own.root, &item.folder))
                .map(|item| Shown {
                    name: item.name.clone(),
                    path: item.path.clone(),
                    folder: item.folder.clone(),
                    pinned: false,
                }),
        );
        shown
    }

    /// The tracked repositories that can still be added.
    #[must_use]
    pub fn others(&self) -> Vec<&Tracked> {
        let shown = self.shown();
        let taken = |path: &str| match self.own {
            Some(own) => {
                same(&own.project_root, path)
                    || own.members.iter().any(|item| same(&item.path, path))
            }
            None => {
                !self.in_place
                    || self.folder.is_some_and(|folder| same(folder, path))
                    || shown.iter().any(|item| same(&item.path, path))
            }
        };
        self.tracked
            .iter()
            .filter(|item| item.git && !taken(&item.path))
            .collect()
    }

    /// Whether one can be added by hand.
    #[must_use]
    pub fn open(&self) -> bool {
        self.own.is_some() || (self.in_place && self.tracked.iter().any(|item| item.git))
    }

    /// Whether the card has a part for them at all.
    #[must_use]
    pub fn offered(&self) -> bool {
        self.open() || !self.touched.is_empty()
    }
}

/// What a new worktree can get besides the project's own folder.
#[must_use]
pub fn choices(tracked: &[Tracked]) -> Vec<&Tracked> {
    tracked
        .iter()
        .filter(|item| item.git && !item.empty)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracked(name: &str) -> Tracked {
        Tracked {
            name: name.into(),
            path: format!("/p/{name}"),
            git: true,
            empty: false,
        }
    }
    fn touched(name: &str) -> Touched {
        Touched {
            name: name.into(),
            path: format!("/p/{name}"),
            folder: format!("/p/{name}"),
        }
    }
    fn names(shown: &[Shown]) -> Vec<&str> {
        shown.iter().map(|item| item.name.as_str()).collect()
    }

    #[test]
    fn pinned_ones_come_first_and_once() {
        let all = [tracked("api"), tracked("web"), tracked("docs")];
        let changed = [touched("web"), touched("api")];
        let pins = ["/p/docs".to_owned(), "/p/web".to_owned()];
        let reach = Reach {
            tracked: &all,
            touched: &changed,
            pinned: &pins,
            folder: Some("/p"),
            in_place: true,
            ..Reach::default()
        };
        let shown = reach.shown();
        assert_eq!(names(&shown), ["docs", "web", "api"]);
        assert!(shown[1].pinned && !shown[2].pinned);
        assert!(reach.others().is_empty());
        let here = Reach {
            folder: Some("/p/api"),
            pinned: &[],
            touched: &[],
            ..reach
        };
        let others: Vec<_> = here.others().iter().map(|i| i.name.as_str()).collect();
        assert_eq!(others, ["web", "docs"]);
    }

    #[test]
    fn a_folder_of_its_own_shows_what_is_in_it() {
        let all = [tracked("api"), tracked("web"), tracked("docs")];
        let member = |name: &str| Member {
            name: name.into(),
            path: format!("/p/{name}"),
            worktree: format!("/t/{name}"),
        };
        let own = OwnFolder {
            root: "/t".into(),
            project_root: "/p".into(),
            project: false,
            members: vec![member("api"), member("web")],
        };
        let inside = Touched {
            name: "vendor".into(),
            path: "/p/web/vendor".into(),
            folder: "/t/web/vendor".into(),
        };
        let changed = [touched("web"), inside, touched("docs")];
        let reach = Reach {
            tracked: &all,
            touched: &changed,
            own: Some(&own),
            ..Reach::default()
        };
        assert_eq!(names(&reach.shown()), ["web", "api", "vendor"]);
        assert_eq!(reach.shown()[0].folder, "/t/web");
        assert_eq!(reach.others().len(), 1);
        assert_eq!(reach.others()[0].name, "docs");
    }

    #[test]
    fn a_worktree_of_one_repository_reaches_no_other() {
        let all = [tracked("api")];
        let pins = ["/p/api".to_owned()];
        let reach = Reach {
            tracked: &all,
            pinned: &pins,
            folder: Some("/w/one"),
            ..Reach::default()
        };
        assert!(reach.shown().is_empty() && reach.others().is_empty());
        assert!(!reach.offered() && !reach.open());
        // What it changed all the same is listed.
        let changed = [touched("api")];
        let reach = Reach {
            touched: &changed,
            ..reach
        };
        assert!(reach.offered() && !reach.open());
    }

    #[test]
    fn a_repository_without_a_commit_cannot_be_chosen() {
        let all = [
            tracked("api"),
            Tracked {
                empty: true,
                ..tracked("new")
            },
            Tracked {
                git: false,
                ..tracked("plain")
            },
        ];
        assert_eq!(choices(&all).len(), 1);
    }

    #[test]
    fn a_repository_says_where_it_lies_unless_its_name_does() {
        let inside = Tracked {
            name: "ui".into(),
            ..tracked("libs/ui")
        };
        assert_eq!(inside.place("/p").as_deref(), Some("libs/ui"));
        assert_eq!(tracked("api").place("/p"), None);
        assert_eq!(tracked("api").place("/other"), None);
    }
}
