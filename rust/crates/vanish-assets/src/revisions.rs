//! Tells an unchanged HTML preview from an edited one. The revision of a page covers the page and
//! the files it has asked for, and no other: an edit elsewhere, even beside it, leaves it alone.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use uuid::Uuid;

const MAX_PAGES: usize = 64;
const MAX_FILES: usize = 256;

/// An opened page: the real workspace root and the page's path below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Page {
    pub root: String,
    pub entry: String,
}

/// `None` while the file is missing.
type FileState = Option<String>;

#[derive(Default)]
struct State {
    version: u64,
    /// The page asks for more files than are followed, so no revision can speak for it.
    overflowed: bool,
    files: HashMap<String, FileState>,
}

#[derive(Default)]
struct Pages {
    /// The page asked about longest ago comes first.
    open: Vec<(Page, Arc<Mutex<State>>)>,
    /// One counter for all pages, so a page followed again never repeats a revision.
    versions: u64,
}

pub(crate) struct Revisions {
    /// The files are forgotten on a restart, so an earlier process's revisions must not match.
    process: String,
    pages: Mutex<Pages>,
}

fn file_state(root: &str, relative: &str) -> FileState {
    let info = std::fs::metadata(Path::new(root).join(relative))
        .ok()
        .filter(std::fs::Metadata::is_file)?;
    let modified = info
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt as _;
        format!(
            "{}:{}:{}.{}",
            info.dev(),
            info.ino(),
            info.ctime(),
            info.ctime_nsec()
        )
    };
    #[cfg(windows)]
    let identity = {
        use std::os::windows::fs::MetadataExt as _;
        info.creation_time().to_string()
    };
    Some(format!("{}:{modified}:{identity}", info.len()))
}

impl Revisions {
    pub(crate) fn new() -> Self {
        Self {
            process: Uuid::new_v4().to_string(),
            pages: Mutex::default(),
        }
    }

    fn next_version(&self) -> u64 {
        let mut pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
        pages.versions += 1;
        pages.versions
    }

    fn record(&self, state: &mut State, relative: &str, now: FileState) {
        if let Some(before) = state.files.get_mut(relative) {
            if *before != now {
                *before = now;
                state.version = self.next_version();
            }
        } else if state.files.len() < MAX_FILES {
            state.files.insert(relative.to_owned(), now);
        } else {
            state.overflowed = true;
            state.files.clear();
        }
    }

    /// Starts following the page if it is new. `None` when it cannot be followed; the client then
    /// reloads whenever the workspace changes.
    pub(crate) fn revision(&self, page: &Page) -> Option<String> {
        let state = {
            let mut pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
            let at = pages.open.iter().position(|(open, _)| open == page);
            let entry = if let Some(at) = at {
                pages.open.remove(at)
            } else {
                pages.versions += 1;
                let state = State {
                    version: pages.versions,
                    ..State::default()
                };
                (page.clone(), Arc::new(Mutex::new(state)))
            };
            let state = Arc::clone(&entry.1);
            pages.open.push(entry);
            if pages.open.len() > MAX_PAGES {
                pages.open.remove(0);
            }
            state
        };
        // Held while the files are compared, so an older read never overwrites a newer one.
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.overflowed {
            return None;
        }
        let mut names: Vec<String> = state.files.keys().cloned().collect();
        if !state.files.contains_key(&page.entry) {
            names.push(page.entry.clone());
        }
        for name in names {
            self.record(&mut state, &name, file_state(&page.root, &name));
        }
        (!state.overflowed).then(|| format!("{}:{}", self.process, state.version))
    }

    /// Counts a file the page asked for, found or not, as part of the page. Call it before the
    /// file is read: a change in between must show as one.
    pub(crate) fn observe(&self, page: &Page, relative: &str) {
        let state = {
            let pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
            let Some((_, state)) = pages.open.iter().find(|(open, _)| open == page) else {
                return;
            };
            Arc::clone(state)
        };
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.overflowed {
            self.record(&mut state, relative, file_state(&page.root, relative));
        }
    }
}
