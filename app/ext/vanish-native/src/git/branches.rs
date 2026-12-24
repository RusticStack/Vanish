//! The branches of a folder as a picker lists them: in pages, by what is typed.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::Duration;

use nsh_core::prelude::*;
use vanish_client::contracts::{VcsListRefsInput, methods};
use vanish_client::git::branches::{self as logic, Paging, Place, Ref};
use vanish_client::git::wire;

use super::ask::ask;
use super::folders::{self, Detail, Folder, Want};
use super::views::{self, List, Value};
use super::world::At;
use super::{Branch, BranchBadge, BranchesState, GitPlace};
use crate::live::Rows;

const PAGE: u64 = 100;
/// The most a server gives at once.
const MOST: u64 = 200;
/// Typing goes on: only the last letter asks.
const TYPING: Duration = Duration::from_millis(60);

thread_local! {
    /// What was listed last of each folder, to know what a chosen name stands for.
    static LISTED: RefCell<HashMap<Folder, Rc<Vec<Ref>>>> = RefCell::new(HashMap::new());
}

/// A branch as a picker showed it.
pub fn listed(folder: &Folder, name: &str) -> Option<Ref> {
    LISTED.with(|all| {
        let all = all.borrow();
        all.get(folder)?
            .iter()
            .find(|item| item.name == name)
            .cloned()
    })
}

/// What a list depends on: when it changes the list is read again.
type Seen = (Option<u64>, Option<String>);

struct Listing {
    /// The name to look for, as Git would write what is typed.
    query: String,
    refs: Rc<Vec<Ref>>,
    next: Option<u64>,
    total: usize,
    loading: bool,
    loading_more: bool,
    error: Option<String>,
    /// Counts the questions: only the last one's answer is taken.
    asked: u64,
    folder: Option<Folder>,
    seen: Option<Seen>,
}

pub struct Picker {
    place: GitPlace,
    for_worktree: bool,
    listing: RefCell<Listing>,
}

fn seen(folder: &Folder) -> Seen {
    folders::with(folder, |state| {
        let status = state.status.as_ref();
        let revision = status.and_then(|status| status.remote.refs_revision);
        (revision, state.branch().map(str::to_owned))
    })
}

impl Picker {
    pub fn new(place: GitPlace, for_worktree: bool) -> Rc<Self> {
        let picker = Rc::new(Self {
            place,
            for_worktree,
            listing: RefCell::new(Listing {
                query: String::new(),
                refs: Rc::new(Vec::new()),
                next: None,
                total: 0,
                loading: false,
                loading_more: false,
                error: None,
                asked: 0,
                folder: None,
                seen: None,
            }),
        });
        // A branch made outside is found when the picker opens.
        picker.load(true, Duration::ZERO);
        picker
    }

    /// Asks for the first page, or as much of the list as is shown.
    fn load(self: &Rc<Self>, refresh: bool, wait: Duration) {
        let Some(folder) = At::of(&self.place).folder else {
            return;
        };
        let (asked, input) = {
            let mut listing = self.listing.borrow_mut();
            listing.asked += 1;
            listing.loading = true;
            listing.loading_more = false;
            listing.seen = Some(seen(&folder));
            if listing.folder.as_ref() != Some(&folder) {
                listing.refs = Rc::new(Vec::new());
                listing.folder = Some(folder.clone());
            }
            let shown = listing.refs.len() as u64;
            let input = VcsListRefsInput {
                cwd: folder.path.clone(),
                query: Some(listing.query.clone()).filter(|query| !query.is_empty()),
                cursor: None,
                include_matching_remote_refs: None,
                ref_kind: None,
                refresh: refresh.then_some(true),
                limit: Some(if wait.is_zero() {
                    shown.clamp(PAGE, MOST)
                } else {
                    PAGE
                }),
            };
            (listing.asked, input)
        };
        self.run(folder, asked, input, wait);
    }

    /// Sends the question. An answer nobody waits for any more is dropped.
    fn run(self: &Rc<Self>, folder: Folder, asked: u64, input: VcsListRefsInput, wait: Duration) {
        let picker: Weak<Self> = Rc::downgrade(self);
        let waits = move || {
            let picker = picker.upgrade()?;
            let current = picker.listing.borrow().asked == asked;
            current.then_some(picker)
        };
        drop(folders::to_the_end(async move {
            if !wait.is_zero() {
                timer(wait).await;
            }
            if waits().is_none() {
                return;
            }
            let first = input.cursor.is_none();
            let answer = ask::<methods::VcsListRefs>(&folder.server, input).await;
            let Some(picker) = waits() else {
                return;
            };
            {
                let mut listing = picker.listing.borrow_mut();
                listing.loading = false;
                listing.loading_more = false;
                match answer {
                    Err(error) => listing.error = Some(error),
                    Ok(page) => {
                        listing.error = None;
                        listing.next = page.next_cursor;
                        listing.total = usize::try_from(page.total_count).unwrap_or(usize::MAX);
                        let mut refs = if first {
                            Vec::new()
                        } else {
                            listing.refs.to_vec()
                        };
                        refs.extend(page.refs.into_iter().map(wire::branch));
                        // The list may have moved between two pages.
                        let mut names = HashSet::new();
                        refs.retain(|item| names.insert(item.name.clone()));
                        listing.refs = Rc::new(refs);
                        let refs = listing.refs.clone();
                        LISTED.with(|all| all.borrow_mut().insert(folder.clone(), refs));
                    }
                }
            }
            views::changed();
        }));
    }

    pub fn search(self: &Rc<Self>, typed: &str) {
        let query = logic::new_name(typed);
        if self.listing.borrow().query == query {
            return;
        }
        self.listing.borrow_mut().query = query;
        self.load(false, TYPING);
        views::changed();
    }

    pub fn more(self: &Rc<Self>) {
        let input = {
            let mut listing = self.listing.borrow_mut();
            let Some(cursor) = listing
                .next
                .filter(|_| !listing.loading && !listing.loading_more)
            else {
                return;
            };
            let Some(folder) = listing.folder.clone() else {
                return;
            };
            listing.loading_more = true;
            let input = VcsListRefsInput {
                cwd: folder.path.clone(),
                query: Some(listing.query.clone()).filter(|query| !query.is_empty()),
                cursor: Some(cursor),
                include_matching_remote_refs: None,
                ref_kind: None,
                refresh: None,
                limit: Some(PAGE),
            };
            (folder, listing.asked, input)
        };
        self.run(input.0, input.1, input.2, Duration::ZERO);
        views::changed();
    }

    pub fn retry(self: &Rc<Self>) {
        self.load(true, Duration::ZERO);
        views::changed();
    }

    /// The folder to follow. Reads the list again when a branch was made, moved or checked out.
    fn wants(self: &Rc<Self>) -> Vec<Want> {
        let at = At::of(&self.place);
        let Some(folder) = at.folder else {
            return Vec::new();
        };
        let stale = {
            let mut listing = self.listing.borrow_mut();
            let now = seen(&folder);
            // The first status says nothing new: the list was asked for a moment ago.
            if listing.seen == Some((None, None)) {
                listing.seen = Some(now.clone());
            }
            let unread = now == (None, None);
            let moved = !unread && !listing.loading && listing.seen.as_ref() != Some(&now);
            listing.folder.as_ref() != Some(&folder) || moved
        };
        if stale {
            self.load(false, Duration::ZERO);
        }
        vec![Want {
            folder,
            detail: Detail::Remote,
        }]
    }

    fn held(&self, at: &At, item: &Ref) -> bool {
        let running = at.chat.as_ref().is_some_and(|chat| chat.running);
        running && !self.for_worktree && !at.beside && !target(at, item).stays
    }

    /// The branches to show. Until the answer for what was typed is here, those of the last one
    /// that fit it: a key pressed at once must not choose another branch.
    fn visible(&self) -> Vec<Ref> {
        let listing = self.listing.borrow();
        let mut refs = logic::paired(listing.refs.to_vec());
        if listing.loading && !listing.query.is_empty() {
            let query = listing.query.to_lowercase();
            refs.retain(|item| item.name.to_lowercase().contains(&query));
        }
        refs
    }

    fn rows(&self) -> Rows<Branch> {
        let at = At::of(&self.place);
        let folder = at.folder.as_ref().map_or("", |folder| folder.path.as_str());
        let row = |item: Ref| {
            let badge = logic::badge(&item, folder).map(|badge| match badge {
                logic::Badge::Current => BranchBadge::Current,
                logic::Badge::Worktree => BranchBadge::Worktree,
                logic::Badge::Remote => BranchBadge::Remote,
                logic::Badge::Default => BranchBadge::Default,
            });
            let row = Branch {
                held: self.held(&at, &item),
                remote: item.remote,
                badge,
                name: item.name,
            };
            (SharedString::from(row.name.clone()), row)
        };
        self.visible().into_iter().map(row).collect()
    }

    fn state(&self) -> BranchesState {
        let at = At::of(&self.place);
        let visible = self.visible();
        let listing = self.listing.borrow();
        let exists = listing.refs.iter().any(|item| item.name == listing.query);
        let offered =
            !self.for_worktree && !listing.query.is_empty() && !listing.loading && !exists;
        let paging = Paging {
            loading: listing.loading,
            loading_more: listing.loading_more,
            shown: if visible.is_empty() {
                0
            } else {
                listing.refs.len()
            },
            total: listing.total,
        };
        BranchesState {
            loading: listing.loading,
            line: if listing.error.is_some() {
                None
            } else {
                logic::line(paging)
            },
            error: listing.error.clone(),
            create: offered.then(|| listing.query.clone()),
            held: visible.iter().any(|item| self.held(&at, item)),
        }
    }
}

/// Where a branch is, or gets, checked out for a place.
pub fn target(at: &At, chosen: &Ref) -> logic::Target {
    if let Some(folder) = at.folder.as_ref().filter(|_| at.beside) {
        // Another repository than the chat's: the chat stays where it is.
        return logic::Target {
            folder: folder.path.clone(),
            worktree: at.worktree.clone(),
            reuses: false,
            stays: true,
        };
    }
    let main = at.main();
    let root = main
        .as_ref()
        .and_then(|main| folders::with(main, |state| state.status.as_ref()?.local.root.clone()));
    let place = Place {
        project: main.as_ref().map_or("", |main| main.path.as_str()),
        root: root.as_deref(),
        worktree: at.worktree.as_deref(),
    };
    logic::target(place, chosen)
}

pub fn views_of(picker: &Rc<Picker>) -> (Value<BranchesState>, List<Branch>) {
    let (a, b, c, d) = (
        picker.clone(),
        picker.clone(),
        picker.clone(),
        picker.clone(),
    );
    (
        views::value(move || a.state(), move || b.wants()),
        views::list(move || c.rows(), move || d.wants()),
    )
}
