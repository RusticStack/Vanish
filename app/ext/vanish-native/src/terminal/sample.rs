//! Shells that are not there, for the app with invented data: they know echo, exit, sleep and clear.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use indexmap::IndexMap;
use nsh_core::prelude::*;
use tokio::sync::Notify;
use vanish_client::terminal::{Screen, Size, TerminalState, TerminalStatus};

use super::shell::Key;
use super::{TerminalInfo, TerminalListing, number};

use crate::live;

const PROMPT: &str = "\x1b[32mPS\x1b[0m C:\\work\\harbor-api> ";

struct Listener {
    id: u64,
    server: String,
    thread: String,
    hear: Callback<Option<TerminalListing>>,
}

thread_local! {
    static ALL: RefCell<IndexMap<Key, Rc<Sample>>> = RefCell::new(IndexMap::new());
    static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

pub struct Sample {
    screen: RefCell<Screen>,
    state: RefCell<TerminalState>,
    line: RefCell<String>,
    busy: RefCell<Option<String>>,
    wake: RefCell<Option<Arc<Notify>>>,
}

/// The shell of a terminal, started when it is not there.
pub fn open(key: &Key) -> Rc<Sample> {
    if let Some(sample) = ALL.with_borrow(|all| all.get(key).cloned()) {
        return sample;
    }
    let sample = Rc::new(Sample {
        screen: RefCell::new(Screen::new(Size { cols: 80, rows: 24 })),
        state: RefCell::new(TerminalState::default()),
        line: RefCell::new(String::new()),
        busy: RefCell::new(None),
        wake: RefCell::new(None),
    });
    sample.start();
    ALL.with_borrow_mut(|all| all.insert(key.clone(), sample.clone()));
    tell();
    sample
}

pub fn close(key: &Key) {
    ALL.with_borrow_mut(|all| all.shift_remove(key));
    tell();
}

pub fn listing(server: &str, thread: &str) -> TerminalListing {
    let terminals = ALL.with_borrow(|all| {
        all.iter()
            .filter(|(key, _)| key.server == server && key.thread == thread)
            .map(|(key, sample)| sample.info(&key.terminal))
            .collect()
    });
    TerminalListing {
        run: "1".to_owned(),
        terminals,
    }
}

pub fn on_change(server: String, thread: String, hear: Callback<Option<TerminalListing>>) -> Stop {
    let id = NEXT.get();
    NEXT.set(id + 1);
    LISTENERS.with_borrow_mut(|all| {
        all.push(Listener {
            id,
            server,
            thread,
            hear,
        });
    });
    Stop::new(move || LISTENERS.with_borrow_mut(|all| all.retain(|held| held.id != id)))
}

fn tell() {
    LISTENERS.with_borrow(|all| {
        for held in all {
            live::tell(&held.hear, Some(listing(&held.server, &held.thread)));
        }
    });
}

impl Sample {
    fn info(&self, terminal: &str) -> TerminalInfo {
        let state = self.state.borrow();
        let busy = self.busy.borrow();
        let name = || match terminal.rsplit_once('-') {
            Some((_, end)) if end.parse::<u32>().is_ok() => format!("Terminal {end}"),
            _ => terminal.to_owned(),
        };
        TerminalInfo {
            id: terminal.to_owned(),
            label: busy.clone().unwrap_or_else(name),
            running: state.status == TerminalStatus::Running,
            busy: busy.is_some(),
            exit_code: number(state.exit_code),
        }
    }

    fn start(&self) {
        *self.state.borrow_mut() = TerminalState {
            status: TerminalStatus::Running,
            ..TerminalState::default()
        };
        self.line.borrow_mut().clear();
        self.busy.replace(None);
        self.print(PROMPT);
    }

    pub fn restart(&self) {
        self.screen.borrow_mut().reset();
        self.start();
        tell();
    }

    pub fn show(&self, size: Size, wake: Arc<Notify>) {
        self.screen.borrow_mut().resize(size);
        wake.notify_one();
        self.wake.replace(Some(wake));
    }

    pub fn hide(&self) {
        self.wake.replace(None);
    }

    pub fn read<R>(&self, read: impl FnOnce(&mut Screen) -> R) -> R {
        read(&mut self.screen.borrow_mut())
    }

    pub fn state(&self) -> TerminalState {
        self.state.borrow().clone()
    }

    fn print(&self, text: &str) {
        self.screen.borrow_mut().feed(text);
        if let Some(wake) = &*self.wake.borrow() {
            wake.notify_one();
        }
    }

    pub fn write(&self, text: &str) {
        for c in text.chars() {
            if self.state.borrow().status != TerminalStatus::Running {
                return;
            }
            match c {
                '\r' => {
                    let line = std::mem::take(&mut *self.line.borrow_mut());
                    self.print("\r\n");
                    self.enter(line.trim());
                }
                '\x7f' if self.line.borrow_mut().pop().is_some() => self.print("\x08 \x08"),
                '\x03' => {
                    self.line.borrow_mut().clear();
                    let ran = self.busy.replace(None).is_some();
                    self.print(&format!("^C\r\n{PROMPT}"));
                    if ran {
                        tell();
                    }
                }
                '\x0c' => {
                    self.screen.borrow_mut().reset();
                    let line = self.line.borrow().clone();
                    self.print(&format!("{PROMPT}{line}"));
                }
                c if !c.is_control() => {
                    self.line.borrow_mut().push(c);
                    self.print(c.encode_utf8(&mut [0; 4]));
                }
                _ => {}
            }
        }
    }

    fn enter(&self, line: &str) {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        match word {
            "" => {}
            "echo" => self.print(&format!("{rest}\r\n")),
            "clear" => {
                self.screen.borrow_mut().reset();
            }
            "sleep" => {
                self.busy.replace(Some(line.to_owned()));
                tell();
                return;
            }
            "exit" => {
                let mut state = self.state.borrow_mut();
                state.status = TerminalStatus::Exited;
                state.exit_code = Some(rest.parse().unwrap_or(0));
                drop(state);
                self.print("");
                tell();
                return;
            }
            _ => self.print(&format!("\x1b[31m{word}: not found\x1b[0m\r\n")),
        }
        self.print(PROMPT);
    }
}
