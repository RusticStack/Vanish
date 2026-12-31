//! Who may work in a workspace folder at the same time. A lease is held until the value is dropped.
//! Taking one blocks, so async callers take it on a blocking thread.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::blocking;
use crate::paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lane {
    Workspace,
    Checkout,
    Terminal,
    TurnStart,
    Editor,
}

const EXCLUSIVE: u32 = u32::MAX;
const SHARED: u32 = 1;

#[derive(Default)]
struct State {
    /// What is held, one row per holder.
    held: Vec<(Lane, String, u32)>,
    /// Checkpoint restores and turn starts under way; `true` marks a restore.
    reserved: Vec<(String, bool)>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    freed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The leases of one server. Clones share them.
#[derive(Clone, Default)]
pub struct Leases(Arc<Shared>);

enum Held {
    Lane(Lane, String, u32),
    Reservation(String, bool),
}

/// Releases what it holds when dropped.
#[must_use]
pub struct Lease {
    shared: Arc<Shared>,
    held: Vec<Held>,
}

impl Lease {
    /// Just before the last source read, exclude editor saves under every root of this
    /// snapshot until confirmation is durable. A save already in progress wins.
    #[must_use]
    pub fn try_block_saves(&mut self) -> bool {
        let roots: Vec<_> = self
            .held
            .iter()
            .filter_map(|held| match held {
                Held::Lane(Lane::Workspace, root, EXCLUSIVE) => Some(root.clone()),
                _ => None,
            })
            .collect();
        let mut state = self.shared.lock();
        if state.held.iter().any(|(lane, path, _)| {
            *lane == Lane::Editor && roots.iter().any(|root| Path::new(path).starts_with(root))
        }) {
            return false;
        }
        for root in roots {
            state.held.push((Lane::Editor, root.clone(), EXCLUSIVE));
            self.held.push(Held::Lane(Lane::Editor, root, EXCLUSIVE));
        }
        true
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        for held in self.held.drain(..) {
            match held {
                Held::Lane(lane, key, weight) => {
                    let row = (lane, key, weight);
                    if let Some(at) = state.held.iter().position(|other| *other == row) {
                        state.held.swap_remove(at);
                    }
                }
                Held::Reservation(key, restore) => {
                    let row = (key, restore);
                    if let Some(at) = state.reserved.iter().position(|other| *other == row) {
                        state.reserved.swap_remove(at);
                    }
                }
            }
        }
        self.shared.freed.notify_all();
    }
}

/// The real path of the nearest folder that exists, followed by what is missing, so that
/// an alias and a checkout that was removed lead to the same key.
fn real_key(cwd: &str) -> String {
    let mut candidate = cwd.to_owned();
    let mut missing: Vec<String> = Vec::new();
    let mut links = 0;
    loop {
        match paths::real_path(&candidate) {
            Ok(ancestor) => {
                return missing
                    .iter()
                    .rev()
                    .fold(ancestor, |path, name| paths::join(&path, name));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => break,
        }
        let parent = paths::parent(&candidate);
        if parent == candidate {
            break;
        }
        if let Ok(target) = std::fs::read_link(&candidate) {
            links += 1;
            if links > 40 {
                break;
            }
            candidate = paths::resolve(&parent, &target.to_string_lossy());
        } else {
            missing.push(paths::basename(&candidate).to_owned());
            candidate = parent;
        }
    }
    paths::absolute(cwd).unwrap_or_else(|_| cwd.to_owned())
}

fn key(cwd: &str) -> String {
    let path = cwd.to_owned();
    let key = blocking::run(cwd, move || real_key(&path)).unwrap_or_else(|error| {
        tracing::warn!(%error, "leasing a folder by the name it was given");
        cwd.to_owned()
    });
    if cfg!(windows) {
        key.to_lowercase()
    } else {
        key
    }
}

impl Leases {
    fn lease(&self) -> Lease {
        Lease {
            shared: Arc::clone(&self.0),
            held: Vec::new(),
        }
    }

    fn take(&self, lease: &mut Lease, lane: Lane, key: &str, weight: u32) {
        let mut state = self.0.lock();
        while state
            .held
            .iter()
            .filter(|(held, path, _)| *held == lane && path == key)
            .fold(0_u32, |sum, (_, _, weight)| sum.saturating_add(*weight))
            > EXCLUSIVE - weight
        {
            state = self
                .0
                .freed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.held.push((lane, key.to_owned(), weight));
        lease.held.push(Held::Lane(lane, key.to_owned(), weight));
    }

    /// Exclusive over the folder: for work that removes, recreates or rewrites it.
    pub fn workspace(&self, cwd: &str) -> Lease {
        let mut lease = self.lease();
        self.take(&mut lease, Lane::Workspace, &key(cwd), EXCLUSIVE);
        lease
    }

    /// `file` is the editor's resolved, case-normalized path, including any new tail.
    pub(crate) fn try_save(&self, file: &str) -> Option<Lease> {
        let mut state = self.0.lock();
        if state.held.iter().any(|(lane, root, weight)| {
            *lane == Lane::Editor && *weight == EXCLUSIVE && Path::new(file).starts_with(root)
        }) {
            return None;
        }
        let mut lease = self.lease();
        state.held.push((Lane::Editor, file.to_owned(), SHARED));
        lease
            .held
            .push(Held::Lane(Lane::Editor, file.to_owned(), SHARED));
        Some(lease)
    }

    /// Reserve every checkout of a move together, or leave them all free. A restore may
    /// target a parent or a subfolder, independently of the checkout's Git lease.
    pub fn try_snapshot(&self, roots: &[String]) -> Option<Lease> {
        let keys: HashSet<_> = roots.iter().map(|root| key(root)).collect();
        let overlaps = |path: &str| {
            keys.iter()
                .any(|key| Path::new(path).starts_with(key) || Path::new(key).starts_with(path))
        };
        let mut state = self.0.lock();
        if state.held.iter().any(|(_, path, _)| overlaps(path))
            || state.reserved.iter().any(|(path, _)| overlaps(path))
        {
            return None;
        }
        let mut lease = self.lease();
        for key in keys {
            state.held.push((Lane::Workspace, key.clone(), EXCLUSIVE));
            lease
                .held
                .push(Held::Lane(Lane::Workspace, key.clone(), EXCLUSIVE));
            state.reserved.push((key.clone(), true));
            lease.held.push(Held::Reservation(key, true));
        }
        Some(lease)
    }

    /// Opening a terminal can recreate a removed worktree, so opens on one path exclude
    /// each other; they hold the folder shared so they do not wait for Git work.
    pub fn terminal(&self, cwd: &str) -> Lease {
        let key = key(cwd);
        let mut lease = self.lease();
        self.take(&mut lease, Lane::Terminal, &key, EXCLUSIVE);
        self.take(&mut lease, Lane::Workspace, &key, SHARED);
        self.take(&mut lease, Lane::TurnStart, &key, SHARED);
        lease
    }

    /// Turn startup can recreate the checkout: apart from terminal startup and local Git
    /// changes, but free to overlap publishing an already prepared branch.
    ///
    /// Several folders at once, in one order whatever order they are listed in.
    pub fn turn_starts(&self, roots: &[&str]) -> Lease {
        let mut keys: Vec<String> = roots.iter().map(|root| key(root)).collect();
        keys.sort();
        keys.dedup();
        let mut lease = self.lease();
        for key in &keys {
            self.take(&mut lease, Lane::Workspace, key, SHARED);
            self.take(&mut lease, Lane::TurnStart, key, EXCLUSIVE);
        }
        lease
    }

    /// Keeps the branch stable and the folder alive through a push and a pull request.
    /// Hold [`Self::local_changes`] too around the steps that change the checkout.
    pub fn git_action(&self, cwd: &str) -> Lease {
        let key = key(cwd);
        let mut lease = self.lease();
        self.take(&mut lease, Lane::Workspace, &key, SHARED);
        self.take(&mut lease, Lane::Checkout, &key, EXCLUSIVE);
        lease
    }

    /// Within [`Self::git_action`]: keeps turns from starting on a half-changed checkout.
    pub fn local_changes(&self, cwd: &str) -> Lease {
        let mut lease = self.lease();
        self.take(&mut lease, Lane::TurnStart, &key(cwd), SHARED);
        lease
    }

    /// A branch switch: reserved before waiting for a push, so no later turn starts on
    /// the outgoing branch.
    pub fn git_checkout(&self, cwd: &str) -> Lease {
        let key = key(cwd);
        let mut lease = self.lease();
        self.take(&mut lease, Lane::Workspace, &key, SHARED);
        self.take(&mut lease, Lane::TurnStart, &key, SHARED);
        self.take(&mut lease, Lane::Checkout, &key, EXCLUSIVE);
        lease
    }

    fn reserve(&self, cwd: &str, restore: bool) -> Lease {
        let key = key(cwd);
        let overlaps =
            |other: &str| Path::new(other).starts_with(&key) || Path::new(&key).starts_with(other);
        let mut state = self.0.lock();
        while state
            .reserved
            .iter()
            .any(|(path, other)| (restore || *other) && overlaps(path))
        {
            state = self
                .0
                .freed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.reserved.push((key.clone(), restore));
        drop(state);
        let mut lease = self.lease();
        lease.held.push(Held::Reservation(key, restore));
        lease
    }

    /// Exclusive over every overlapping workspace while checkpoint files are restored.
    pub fn checkpoint_restore(&self, cwd: &str) -> Lease {
        self.reserve(cwd, true)
    }

    /// Waits out overlapping restores; turn starts never wait on each other.
    pub fn turn_start_reservation(&self, cwd: &str) -> Lease {
        self.reserve(cwd, false)
    }
}

/// One at a time per name, for work that shares something finer than a workspace.
#[derive(Default)]
pub(crate) struct Turns {
    taken: Mutex<HashSet<String>>,
    freed: Condvar,
}

pub(crate) struct Turn<'a> {
    turns: &'a Turns,
    name: String,
}

impl Turns {
    pub(crate) fn wait(&self, name: &str) -> Turn<'_> {
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        while !taken.insert(name.to_owned()) {
            taken = self
                .freed
                .wait(taken)
                .unwrap_or_else(PoisonError::into_inner);
        }
        Turn {
            turns: self,
            name: name.to_owned(),
        }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut taken = self
            .turns
            .taken
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        taken.remove(&self.name);
        self.turns.freed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    /// Takes a lease on another thread and says whether it got it at once.
    fn blocked(
        leases: &Leases,
        take: impl FnOnce(&Leases) -> Lease + Send + 'static,
    ) -> (bool, mpsc::Receiver<()>) {
        let leases = leases.clone();
        let (done, taken) = mpsc::channel();
        std::thread::spawn(move || {
            drop(take(&leases));
            let _ = done.send(());
        });
        (
            taken.recv_timeout(Duration::from_millis(100)).is_err(),
            taken,
        )
    }

    #[test]
    fn a_move_reserves_all_its_checkouts_or_none() {
        let leases = Leases::default();
        let roots = ["/work/a".to_owned(), "/work/b".to_owned()];
        let writer = leases.git_checkout(&roots[1]);
        assert!(leases.try_snapshot(&roots).is_none());
        assert!(leases.try_snapshot(&roots[..1]).is_some());
        drop(writer);
        let restore = leases.checkpoint_restore("/work/a/sub");
        assert!(leases.try_snapshot(&roots).is_none());
        drop(restore);
        let snapshot = leases.try_snapshot(&roots);
        assert!(snapshot.is_some());
        assert!(leases.try_snapshot(&roots[1..]).is_none());
        assert!(leases.try_snapshot(&["/work/ab".into()]).is_some());
        drop(snapshot);
        assert!(leases.try_snapshot(&roots).is_some());
    }

    #[test]
    fn a_save_in_progress_stops_the_final_check_without_blocking_other_saves() {
        let leases = Leases::default();
        let roots = ["/work/a".to_owned(), "/work/b".to_owned()];
        let mut snapshot = leases.try_snapshot(&roots).unwrap();
        let file = key("/work/b/notes/draft");
        let save = leases.try_save(&file).unwrap();
        assert!(!snapshot.try_block_saves());
        assert!(leases.try_save(&key("/work/a/other")).is_some());
        drop(save);
        assert!(snapshot.try_block_saves());
        assert!(leases.try_save(&file).is_none());
        assert!(leases.try_save(&key("/work/a/other")).is_none());
        assert!(leases.try_save(&key("/work/ab/other")).is_some());
        drop(snapshot);
        assert!(leases.try_save(&file).is_some());
    }

    #[test]
    fn exclusive_leases_wait_and_shared_ones_do_not() {
        let leases = Leases::default();
        let terminal = leases.terminal("/work/a");
        // A push may run while a terminal is open; removing the folder may not.
        assert!(!blocked(&leases, |l| l.git_action("/work/a")).0);
        assert!(!blocked(&leases, |l| l.workspace("/work/other")).0);
        let (waits, removed) = blocked(&leases, |l| l.workspace("/work/a"));
        assert!(waits);
        drop(terminal);
        assert!(removed.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn a_restore_excludes_turns_in_overlapping_folders() {
        let leases = Leases::default();
        let restore = leases.checkpoint_restore("/work/a");
        assert!(!blocked(&leases, |l| l.turn_start_reservation("/work/ab")).0);
        let (waits, started) = blocked(&leases, |l| l.turn_start_reservation("/work/a/inner"));
        assert!(waits);
        drop(restore);
        assert!(started.recv_timeout(Duration::from_secs(5)).is_ok());
    }
}
