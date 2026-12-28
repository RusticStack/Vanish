//! What a provider shows while it works and is never stored: command output and prompt
//! suggestions. Also who is looking at which thread.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use tokio::sync::{Notify, watch};
use vanish_ansi::TerminalScreen;
use vanish_contracts::{RunId, ThreadId, TurnItemId};

/// Commands whose tail is held while they write, and finished ones beyond that.
const MAX_COMMANDS: usize = 64 + 16;
/// Raw text a subscriber may accumulate before it is sent the tail instead.
const MAX_APPEND_BYTES: usize = 16 * 1024;
/// Threads with a suggestion held.
const MAX_SUGGESTIONS: usize = 256;

type Command = (ThreadId, TurnItemId);

/// What one subscriber of a command's output has not been sent.
#[derive(Debug)]
struct Unsent {
    append: String,
    /// The whole tail is due.
    replace: bool,
    /// ... because the subscriber fell behind.
    overflowed: bool,
}

#[derive(Debug)]
pub(super) struct Watcher {
    unsent: Mutex<Unsent>,
    pub(super) wake: Notify,
}

/// What a subscriber is to be sent next.
pub(super) enum Due {
    /// The whole tail. `overflowed` asks for a longer pause before the next.
    Replace {
        text: String,
        truncated: bool,
        overflowed: bool,
    },
    Append {
        text: String,
        truncated: bool,
    },
    /// Nothing is held for the command.
    Nothing,
}

#[derive(Debug, Default)]
struct Commands {
    /// The least recently written first.
    screens: Vec<(Command, TerminalScreen)>,
    watchers: HashMap<Command, Vec<Weak<Watcher>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing panics while holding these locks, and their data stays consistent.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What providers and subscribers share. [`crate::sessions`] writes, subscribers read.
#[derive(Debug)]
pub struct Live {
    commands: Mutex<Commands>,
    suggestions: Mutex<HashMap<ThreadId, (RunId, String)>>,
    suggested: watch::Sender<()>,
    views: watch::Sender<()>,
    viewers: Arc<Mutex<HashMap<ThreadId, u32>>>,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            commands: Mutex::default(),
            suggestions: Mutex::default(),
            suggested: watch::Sender::new(()),
            views: watch::Sender::new(()),
            viewers: Arc::default(),
        }
    }
}

/// A subscriber looking at a thread, until dropped.
#[derive(Debug)]
pub(crate) struct Viewing {
    views: watch::Sender<()>,
    viewers: Arc<Mutex<HashMap<ThreadId, u32>>>,
    thread_id: ThreadId,
}

impl Drop for Viewing {
    fn drop(&mut self) {
        let mut viewers = lock(&self.viewers);
        if let Some(count) = viewers.get_mut(&self.thread_id) {
            *count -= 1;
            if *count == 0 {
                viewers.remove(&self.thread_id);
                drop(viewers);
                self.views.send_replace(());
            }
        }
    }
}

impl Live {
    pub fn command_output(
        &self,
        thread_id: &ThreadId,
        item_id: &TurnItemId,
        chunk: &str,
        replace: bool,
    ) {
        if chunk.is_empty() {
            return;
        }
        let command = (thread_id.clone(), item_id.clone());
        let mut commands = lock(&self.commands);
        let held = commands.screens.iter().position(|(key, _)| *key == command);
        let mut screen = match held.map(|at| commands.screens.remove(at)) {
            Some((_, screen)) if !replace => screen,
            _ => TerminalScreen::default(),
        };
        screen.append(chunk);
        commands.screens.push((command.clone(), screen));
        if commands.screens.len() > MAX_COMMANDS {
            let (evicted, _) = commands.screens.remove(0);
            // Their state is gone: the next frame is the whole tail.
            for watcher in commands.watchers.get(&evicted).into_iter().flatten() {
                if let Some(watcher) = watcher.upgrade() {
                    let mut unsent = lock(&watcher.unsent);
                    unsent.replace = true;
                    unsent.append.clear();
                }
            }
        }
        let Some(watchers) = commands.watchers.get(&command) else {
            return;
        };
        for watcher in watchers.iter().filter_map(Weak::upgrade) {
            let mut unsent = lock(&watcher.unsent);
            if replace {
                unsent.replace = true;
                unsent.overflowed = false;
                unsent.append.clear();
            } else if !unsent.replace {
                unsent.append.push_str(chunk);
                if unsent.append.len() > MAX_APPEND_BYTES {
                    unsent.replace = true;
                    unsent.overflowed = true;
                    unsent.append = String::new();
                }
            }
            drop(unsent);
            watcher.wake.notify_one();
        }
    }

    /// Empty `text` withdraws it.
    pub fn prompt_suggestion(&self, thread_id: &ThreadId, run_id: &RunId, text: &str) {
        {
            let mut suggestions = lock(&self.suggestions);
            if text.is_empty() {
                suggestions.remove(thread_id);
            } else {
                // A suggestion is only a convenience; the oldest need not be found.
                if suggestions.len() >= MAX_SUGGESTIONS && !suggestions.contains_key(thread_id) {
                    let other = suggestions.keys().next().cloned();
                    other.and_then(|other| suggestions.remove(&other));
                }
                suggestions.insert(thread_id.clone(), (run_id.clone(), text.to_owned()));
            }
        }
        self.suggested.send_replace(());
    }

    /// How many thread subscriptions look at the thread.
    #[must_use]
    pub fn viewers(&self, thread_id: &ThreadId) -> u32 {
        lock(&self.viewers).get(thread_id).copied().unwrap_or(0)
    }

    pub(crate) fn view_changes(&self) -> watch::Receiver<()> {
        self.views.subscribe()
    }

    pub(crate) fn open_threads(&self) -> HashSet<ThreadId> {
        lock(&self.viewers).keys().cloned().collect()
    }

    pub(crate) fn view(&self, thread_id: &ThreadId) -> Viewing {
        let first = {
            let mut viewers = lock(&self.viewers);
            let count = viewers.entry(thread_id.clone()).or_default();
            *count += 1;
            *count == 1
        };
        if first {
            self.views.send_replace(());
        }
        Viewing {
            views: self.views.clone(),
            viewers: Arc::clone(&self.viewers),
            thread_id: thread_id.clone(),
        }
    }

    pub(super) fn suggestion(&self, thread_id: &ThreadId) -> Option<(RunId, String)> {
        lock(&self.suggestions).get(thread_id).cloned()
    }

    pub(super) fn suggestion_changes(&self) -> watch::Receiver<()> {
        self.suggested.subscribe()
    }

    /// Starts following a command's output. Its first frame is the whole tail.
    pub(super) fn watch(&self, command: &Command) -> Arc<Watcher> {
        let watcher = Arc::new(Watcher {
            unsent: Mutex::new(Unsent {
                append: String::new(),
                replace: true,
                overflowed: false,
            }),
            wake: Notify::new(),
        });
        let mut commands = lock(&self.commands);
        // Those that stopped following are forgotten here.
        commands.watchers.retain(|_, watchers| {
            watchers.retain(|watcher| watcher.strong_count() > 0);
            !watchers.is_empty()
        });
        commands
            .watchers
            .entry(command.clone())
            .or_default()
            .push(Arc::downgrade(&watcher));
        watcher
    }

    /// Makes the next frame the whole tail.
    pub(super) fn resend(watcher: &Watcher) {
        lock(&watcher.unsent).replace = true;
    }

    pub(super) fn due(&self, command: &Command, watcher: &Watcher) -> Due {
        let commands = lock(&self.commands);
        let Some((_, screen)) = commands.screens.iter().find(|(key, _)| key == command) else {
            return Due::Nothing;
        };
        let mut unsent = lock(&watcher.unsent);
        if unsent.replace {
            let overflowed = unsent.overflowed;
            unsent.replace = false;
            unsent.overflowed = false;
            unsent.append.clear();
            // With the terminal's state, so that later appends read the same.
            return Due::Replace {
                text: screen.resume_text(),
                truncated: screen.truncated(),
                overflowed,
            };
        }
        Due::Append {
            text: std::mem::take(&mut unsent.append),
            truncated: screen.truncated(),
        }
    }

    /// The tail held for a command, as plain stored output reads.
    pub(super) fn tail(&self, command: &Command) -> Option<vanish_ansi::Output> {
        let commands = lock(&self.commands);
        commands
            .screens
            .iter()
            .find(|(key, _)| key == command)
            .map(|(_, screen)| screen.format())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_and_last_view_notify() -> Result<(), Box<dyn std::error::Error>> {
        let id = ThreadId::new("thread:1")?;
        let live = Live::default();
        let mut changes = live.view_changes();
        assert!(!changes.has_changed()?);
        let one = live.view(&id);
        assert!(changes.has_changed()?);
        changes.mark_unchanged();
        assert_eq!(live.open_threads(), HashSet::from([id.clone()]));
        let two = live.view(&id);
        drop(one);
        assert_eq!(live.viewers(&id), 1);
        assert!(!changes.has_changed()?);
        drop(two);
        assert!(changes.has_changed()?);
        assert!(live.open_threads().is_empty());
        Ok(())
    }
}
