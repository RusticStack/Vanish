//! What a terminal asks of its server, on the client thread.

use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::{mpsc, watch};
use vanish_contracts::{
    Rpc, TerminalAttachInput, TerminalResizeInput, TerminalWriteInput,
    TerminalWriteInputBracketedPaste as Phase, methods,
};
use vanish_rpc::{Acks, CallError};

use super::screen::Size;
use super::session::{Message, Shared, What};
use crate::client::{Job, submit};
use crate::core::{Core, Session, Task};
use crate::errors::CommandError;
use crate::mode::{Mode, while_wanted};
use crate::shell_sync::{retry_delay, session_after};
use crate::{Client, commands};

/// History asked for when a terminal is opened, as the server keeps it for its viewers.
const HISTORY: u64 = 512 * 1024;
/// Longest text of one write, in UTF-16 units.
const WRITE_MOST: usize = 65_536;
/// The shell hears of a size that stays this long: redrawing at every step of a drag flickers.
const SIZE_SETTLES: Duration = Duration::from_millis(150);

/// Text for the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Input {
    pub text: String,
    /// Each character is one byte.
    pub binary: bool,
    /// An answer of the terminal itself, not typed.
    pub reply: bool,
}

/// Reaches the client thread and the thread that prints, for as long as the client runs.
#[derive(Clone)]
pub(super) struct Handle {
    jobs: mpsc::Sender<Job>,
    ids: Arc<std::sync::atomic::AtomicU64>,
    printing: Option<Printer>,
}

/// Starts tasks on the thread that prints for all terminals.
pub(crate) type Printer = mpsc::UnboundedSender<PrintTask>;
type PrintTask = std::pin::Pin<Box<dyn Future<Output = ()> + Send>>;

/// A task of the client thread; dropping this ends it.
pub(super) struct Running {
    id: u64,
    jobs: mpsc::Sender<Job>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let id = self.id;
        submit(
            &self.jobs,
            Box::new(move |core| {
                core.with(|state| state.feeds.remove(&id));
            }),
        );
    }
}

/// The thread that prints. It ends when the last terminal and the client are gone.
pub(crate) fn start_printer() -> Option<Printer> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .ok()?;
    let (tasks, mut waiting) = mpsc::unbounded_channel::<PrintTask>();
    std::thread::Builder::new()
        .name("vanish-terminals".to_owned())
        .spawn(move || {
            runtime.block_on(async move {
                while let Some(task) = waiting.recv().await {
                    tokio::spawn(task);
                }
            });
        })
        .ok()?;
    Some(tasks)
}

impl Client {
    pub(super) fn terminal_handle(&self) -> Handle {
        Handle {
            jobs: self.jobs(),
            ids: self.feed_ids(),
            printing: self.printer(),
        }
    }
}

impl Handle {
    pub fn printing(&self, task: impl Future<Output = ()> + Send + 'static) {
        if let Some(printing) = &self.printing {
            // Refused only when the thread is gone, and then the app is ending.
            let _ = printing.send(Box::pin(task));
        }
    }

    fn run<F: Future<Output = ()> + 'static>(
        &self,
        shared: &Shared,
        work: impl FnOnce(Rc<Core>) -> F + Send + 'static,
    ) -> Running {
        let id = self.ids.fetch_add(1, Ordering::Relaxed) + 1;
        let server = shared.server.clone();
        submit(
            &self.jobs,
            Box::new(move |core| {
                let task = Task::spawn(work(core.clone()));
                core.with(|state| state.feeds.insert(id, (server, task)));
            }),
        );
        Running {
            id,
            jobs: self.jobs.clone(),
        }
    }

    pub fn following(&self, shared: Arc<Shared>, out: mpsc::Sender<Message>) -> Running {
        self.run(&shared.clone(), move |core| async move {
            let work = || follow(&core, &shared, &out);
            while_wanted(&core.mode, Mode::is_foreground, work, || {}).await;
        })
    }

    pub fn writing(
        &self,
        shared: Arc<Shared>,
        input: mpsc::UnboundedReceiver<Input>,
        sizes: watch::Receiver<Option<Size>>,
    ) -> Running {
        self.run(&shared.clone(), move |core| async move {
            tokio::join!(
                write(&core, &shared, input),
                send_sizes(&core, &shared, sizes)
            );
        })
    }
}

/// Subscribes on each connection, from where the screen is.
async fn follow(core: &Core, shared: &Shared, out: &mpsc::Sender<Message>) {
    let Some(mut sessions) =
        core.with(|state| Some(state.servers.get(&shared.server)?.session.subscribe()))
    else {
        return;
    };
    let mut ended = 0;
    let mut failures = 0;
    loop {
        let Some(session) = session_after(&mut sessions, ended).await else {
            return;
        };
        ended = session.generation;
        let over = tokio::select! {
            over = attach(shared, &session, out) => over,
            changed = sessions.changed() => {
                if changed.is_err() {
                    return;
                }
                false
            }
        };
        if over {
            return;
        }
        tokio::time::sleep(retry_delay(failures)).await;
        failures += 1;
    }
}

fn attach_input(shared: &Shared) -> (u64, TerminalAttachInput) {
    let mut inner = shared.lock();
    inner.attempt += 1;
    let size = inner.fitting();
    let spec = &shared.spec;
    let resume = inner.answered;
    let input = TerminalAttachInput {
        thread_id: spec.thread.to_string(),
        terminal_id: spec.terminal.clone(),
        supports_snapshot_sequence_state: Some(true),
        max_history_bytes: Some(HISTORY),
        after_sequence: inner.generation.as_ref().and(inner.sequence),
        session_generation: inner.generation.clone(),
        cwd: spec.cwd.clone(),
        worktree_path: spec.cwd.as_ref().map(|_| spec.worktree_path.clone()),
        cols: Some(size.cols.into()),
        rows: Some(size.rows.into()),
        env: (!spec.env.is_empty()).then(|| spec.env.clone()),
        provider_instance_id: None,
        stop_on_settle: spec.stop_on_settle.then_some(true),
        restart_if_not_running: (!resume && spec.cwd.is_some()).then_some(true),
        resume: resume.then_some(true),
    };
    (inner.attempt, input)
}

/// Hands on one subscription's output. True when there will be no more.
async fn attach(shared: &Shared, session: &Session, out: &mpsc::Sender<Message>) -> bool {
    let (attempt, input) = attach_input(shared);
    let method = methods::TerminalAttach::METHOD.name();
    let error = match session.client.subscribe(method, &input, Acks::Each).await {
        Err(error) => error,
        Ok(mut values) => loop {
            match values.next_chunk().await {
                Some(Ok(chunk)) => {
                    let what = What::Chunk(chunk);
                    if out.send(Message { attempt, what }).await.is_err() {
                        return true;
                    }
                }
                Some(Err(error)) => break error,
                None => return true,
            }
        },
    };
    if matches!(error, CallError::Disconnected(_)) {
        return false;
    }
    let what = What::Failed(CommandError::from_call::<methods::TerminalAttach>(&error));
    let _ = out.send(Message { attempt, what }).await;
    true
}

async fn call<M: Rpc>(core: &Core, shared: &Shared, input: &impl Serialize) -> bool {
    let Ok(session) = commands::current_session(core, &shared.server) else {
        return false;
    };
    session.client.call(M::METHOD.name(), input).await.is_ok()
}

async fn send_sizes(core: &Core, shared: &Shared, mut sizes: watch::Receiver<Option<Size>>) {
    while sizes.changed().await.is_ok() {
        while let Ok(changed) = tokio::time::timeout(SIZE_SETTLES, sizes.changed()).await {
            if changed.is_err() {
                return;
            }
        }
        let Some(size) = *sizes.borrow_and_update() else {
            continue;
        };
        let input = TerminalResizeInput {
            thread_id: shared.spec.thread.to_string(),
            terminal_id: shared.spec.terminal.clone(),
            cols: size.cols.into(),
            rows: size.rows.into(),
        };
        // Once more if it fails; after that the next attach carries the size.
        if !call::<methods::TerminalResize>(core, shared, &input).await {
            call::<methods::TerminalResize>(core, shared, &input).await;
        }
    }
}

/// Ctrl+C and Ctrl+D pass whatever still waits before them.
fn interrupts(input: &Input) -> bool {
    !input.reply && input.text.len() < 16 && input.text.contains(['\x03', '\x04'])
}

/// Splits text into writes, never inside a character.
fn pieces(text: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let (mut start, mut units) = (0, 0);
    for (at, c) in text.char_indices() {
        if units + c.len_utf16() > WRITE_MOST {
            pieces.push(&text[start..at]);
            (start, units) = (at, 0);
        }
        units += c.len_utf16();
    }
    pieces.push(&text[start..]);
    pieces
}

fn write_input(shared: &Shared, data: &str, input: &Input) -> TerminalWriteInput {
    let inner = shared.lock();
    TerminalWriteInput {
        thread_id: shared.spec.thread.to_string(),
        terminal_id: shared.spec.terminal.clone(),
        data: data.to_owned(),
        bracketed_paste: None,
        plain_write: None,
        binary: input.binary.then_some(true),
        reply: input.reply.then_some(true),
        // What was typed for one shell must not reach the next one.
        expected_pid: inner.pid.filter(|_| inner.conditional_writes),
    }
}

/// Sends input in order. What fits one write goes out at once, without waiting for the one
/// before; a longer text goes piece by piece, and what is typed meanwhile waits.
async fn write(core: &Rc<Core>, shared: &Arc<Shared>, mut typed: mpsc::UnboundedReceiver<Input>) {
    let mut waiting: VecDeque<Input> = VecDeque::new();
    loop {
        let input = match waiting.pop_front() {
            Some(input) => input,
            None => match typed.recv().await {
                Some(input) => input,
                None => return,
            },
        };
        let pieces = pieces(&input.text);
        if let [only] = pieces[..] {
            send(core, shared, write_input(shared, only, &input));
            continue;
        }
        let bracketed = input.text.starts_with("\x1b[200~") && input.text.ends_with("\x1b[201~");
        let framed = |data: &str, phase: Phase| {
            let mut write = write_input(shared, data, &input);
            if bracketed {
                write.bracketed_paste = Some(phase);
            } else {
                write.plain_write = Some(phase);
            }
            write
        };
        let last = pieces.len() - 1;
        let mut stopped = false;
        for (index, piece) in pieces.iter().enumerate() {
            let write = framed(
                piece,
                match index {
                    0 => Phase::Start,
                    _ if index == last => Phase::End,
                    _ => Phase::Continue,
                },
            );
            let mut sending = std::pin::pin!(call::<methods::TerminalWrite>(core, shared, &write));
            let sent = loop {
                tokio::select! {
                    sent = &mut sending => break sent,
                    next = typed.recv() => match next {
                        Some(next) if interrupts(&next) => {
                            stopped = true;
                            waiting.clear();
                            send(core, shared, write_input(shared, &next.text, &next));
                        }
                        Some(next) => waiting.push_back(next),
                        None => return,
                    },
                }
            };
            stopped |= !sent;
            if stopped {
                if index < last || !sent {
                    let end = if bracketed { "\x1b[201~" } else { "" };
                    let abort = framed(end, Phase::Abort);
                    call::<methods::TerminalWrite>(core, shared, &abort).await;
                }
                break;
            }
        }
    }
}

/// Sends without waiting for the answer. The connection keeps the order.
fn send(core: &Rc<Core>, shared: &Arc<Shared>, write: TerminalWriteInput) {
    let (core, shared) = (core.clone(), shared.clone());
    tokio::task::spawn_local(async move {
        // It fails when no shell runs or the connection is gone; the state shows both.
        call::<methods::TerminalWrite>(&core, &shared, &write).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_split_between_characters() {
        let text = "😀".repeat(WRITE_MOST / 2) + "a" + &"b".repeat(WRITE_MOST);
        let split = pieces(&text);
        assert_eq!(split.concat(), text);
        assert_eq!(split.len(), 3);
        assert!(
            split
                .iter()
                .all(|piece| piece.encode_utf16().count() <= WRITE_MOST)
        );
        assert_eq!(pieces("ls\r"), ["ls\r"]);
    }
}
