//! All ordered operations share one channel. Admission reserves the matching release before
//! an open can succeed, so even dropping the last listener of a full client cannot block.

use std::collections::HashMap;
use std::rc::Rc;

use parking_lot::Mutex;
use tokio::sync::mpsc::{OwnedPermit, Sender, error::TrySendError};

use super::{ChatKey, CommandError, Core, Job, ServerKey, Task, close_chat, open_chat};
use crate::{Id, activity};

const COMMANDS: usize = 4096;
const LIFECYCLE: usize = 512;
const INTERRUPTS: usize = 64;
pub(super) const CAPACITY: usize = COMMANDS + LIFECYCLE + INTERRUPTS;

pub(super) enum Work {
    Command,
    Control,
    Interrupt,
}

/// Check the reserve after taking the slot so concurrent producers cannot spend it twice.
pub(super) fn reserve(jobs: &Sender<Job>, work: Work) -> Result<OwnedPermit<Job>, CommandError> {
    let permit = jobs
        .clone()
        .try_reserve_owned()
        .map_err(|error| match error {
            TrySendError::Closed(_) => CommandError::Stopped,
            TrySendError::Full(_) => CommandError::Busy,
        })?;
    let keep = match work {
        Work::Command => LIFECYCLE + INTERRUPTS,
        Work::Control => INTERRUPTS,
        Work::Interrupt => 0,
    };
    if jobs.capacity() < keep {
        return Err(CommandError::Busy);
    }
    Ok(permit)
}

#[derive(Default)]
pub(super) struct Readers(Mutex<HashMap<ChatKey, Vec<OwnedPermit<Job>>>>);

impl Readers {
    pub fn open(&self, jobs: &Sender<Job>, key: ChatKey) -> Result<(), CommandError> {
        let start = reserve(jobs, Work::Control)?;
        let end = reserve(jobs, Work::Control)?;
        let mut readers = self.0.lock();
        readers.entry(key.clone()).or_default().push(end);
        start.send(Box::new(move |core| open_chat(core, key)));
        Ok(())
    }

    pub fn close(&self, key: ChatKey) {
        let mut readers = self.0.lock();
        if let Some(ends) = readers.get_mut(&key)
            && let Some(end) = ends.pop()
        {
            if ends.is_empty() {
                readers.remove(&key);
            }
            end.send(Box::new(move |core| close_chat(core, key)));
        }
    }
}

struct Editing {
    readers: usize,
    end: OwnedPermit<Job>,
}

#[derive(Default)]
pub(super) struct Edits(Mutex<HashMap<(ChatKey, Id), Editing>>);

impl Edits {
    pub fn change(
        &self,
        jobs: &Sender<Job>,
        chat: ChatKey,
        run: Id,
        editing: bool,
    ) -> Result<(), CommandError> {
        use std::collections::hash_map::Entry;

        let mut edits = self.0.lock();
        match edits.entry((chat, run)) {
            Entry::Vacant(slot) if editing => {
                let start = reserve(jobs, Work::Control)?;
                let end = reserve(jobs, Work::Control)?;
                let (chat, run) = slot.key().clone();
                slot.insert(Editing { readers: 1, end });
                start.send(Box::new(move |core| {
                    activity::set_editing(core, chat, run, true)
                }));
            }
            Entry::Occupied(mut held) if editing => held.get_mut().readers += 1,
            Entry::Occupied(mut held) => {
                held.get_mut().readers -= 1;
                if held.get().readers == 0 {
                    let ((chat, run), edit) = held.remove_entry();
                    edit.end.send(Box::new(move |core| {
                        activity::set_editing(core, chat, run, false)
                    }));
                }
            }
            Entry::Vacant(_) => {}
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Subscription(Option<(u64, OwnedPermit<Job>)>);

impl Subscription {
    pub(crate) fn start<F: Future<Output = ()> + 'static>(
        jobs: &Sender<Job>,
        server: ServerKey,
        id: u64,
        work: impl FnOnce(Rc<Core>) -> F + Send + 'static,
    ) -> Result<Self, CommandError> {
        let start = reserve(jobs, Work::Command)?;
        let end = reserve(jobs, Work::Command)?;
        start.send(Box::new(move |core| {
            let task = Task::spawn(work(core.clone()));
            core.with(|state| state.feeds.insert(id, (server, task)));
        }));
        Ok(Self(Some((id, end))))
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some((id, end)) = self.0.take() {
            end.send(Box::new(move |core| {
                core.with(|state| state.feeds.remove(&id));
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::{Client, FeedEvent, Options, ServerTarget, ThreadCommand};

    #[test]
    fn full_command_queue_returns_while_the_client_is_paused() {
        let client = Client::start(Options::default()).unwrap();
        let jobs = client.jobs();
        let (entered, paused) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        let limit = Duration::from_secs(10);
        assert!(
            jobs.try_send(Box::new(move |_| {
                entered.send(()).unwrap();
                wait.recv_timeout(limit).unwrap();
            }))
            .is_ok()
        );
        paused.recv_timeout(limit).unwrap();
        for _ in 0..COMMANDS {
            reserve(&jobs, Work::Command)
                .unwrap()
                .send(Box::new(|_| {}));
        }
        let mut denied = client.answer(|_| async { Ok(()) });
        assert_eq!(denied.try_take(), Some(Err(CommandError::Busy)));
        let mut transfer = client.transfer::<(), _>(|_, _, _| async {});
        assert!(matches!(
            transfer.try_next(),
            Some(FeedEvent::Failed(CommandError::Busy))
        ));
        assert!(client.take_changes().feeds.contains(&transfer.id));
        for n in 0..COMMANDS {
            client.set_focused(n % 2 == 0);
            client.note_use();
        }
        assert_eq!(jobs.capacity(), LIFECYCLE + INTERRUPTS);
        let server = ServerKey::new("desk");
        let chat = ChatKey::new(server.clone(), "chat");
        client.add_server(ServerTarget::new(server, "Desk", ""));
        assert!(client.open_chat(chat.clone()));
        client.retry_chat(chat.clone());
        assert!(client.open_chat(chat.clone()));
        client.close_chat(chat.clone());
        // Capture the counts synchronously at each place in the FIFO.
        let (send, received) = mpsc::channel();
        let capture = || {
            let sent = send.clone();
            let key = chat.clone();
            reserve(&jobs, Work::Interrupt)
                .unwrap()
                .send(Box::new(move |core| {
                    let readers =
                        core.with(|state| state.chat(&key).map(|(entry, _)| entry.readers));
                    sent.send(readers).unwrap();
                }));
        };
        capture();
        while let Ok(permit) = reserve(&jobs, Work::Control) {
            permit.send(Box::new(|_| {}));
        }
        assert_eq!(jobs.capacity(), INTERRUPTS);
        assert!(!client.open_chat(chat.clone()));
        assert!(client.take_changes().busy);
        let mut stop = client.thread_command(chat.clone(), ThreadCommand::Interrupt { run: None });
        assert!(stop.try_take().is_none());
        client.close_chat(chat.clone());
        capture();
        resume.send(()).unwrap();
        assert_eq!(received.recv_timeout(limit).unwrap(), Some(1));
        assert_eq!(received.recv_timeout(limit).unwrap(), Some(0));
        assert!(matches!(stop.wait(), Err(CommandError::NotConnected(_))));
    }

    #[test]
    fn subscription_drops_in_order_even_with_every_interrupt_slot_in_use() {
        let client = Client::start(Options::default()).unwrap();
        let jobs = client.jobs();
        let (resume, wait) = mpsc::channel();
        let (sent, received) = mpsc::channel();
        let limit = Duration::from_secs(10);
        let (started, barrier) = mpsc::channel();
        assert!(
            jobs.try_send(Box::new(move |_| {
                started.send(()).unwrap();
                wait.recv_timeout(limit).unwrap();
            }))
            .is_ok()
        );
        barrier.recv_timeout(limit).unwrap();
        let server = ServerKey::new("desk");
        let subscription =
            Subscription::start(&jobs, server, 101, |_| std::future::pending()).unwrap();
        let last = reserve(&jobs, Work::Interrupt).unwrap();
        let mut held = Vec::new();
        reserve(&jobs, Work::Interrupt)
            .unwrap()
            .send(Box::new(|core| {
                assert!(core.with(|state| state.feeds.contains_key(&101)));
            }));
        while let Ok(slot) = reserve(&jobs, Work::Interrupt) {
            held.push(slot);
        }
        assert!(matches!(
            reserve(&jobs, Work::Interrupt),
            Err(CommandError::Busy)
        ));
        drop(subscription);
        last.send(Box::new(move |core| {
            sent.send(core.with(|state| state.feeds.is_empty()))
                .unwrap();
        }));
        resume.send(()).unwrap();
        assert!(received.recv_timeout(limit).unwrap());
        drop(held);
        drop(client);
        assert!(matches!(
            reserve(&jobs, Work::Command),
            Err(CommandError::Stopped)
        ));
    }
}
