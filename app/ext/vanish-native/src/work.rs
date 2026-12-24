//! What a class behind a screen needs: work that goes on beside it and ends with it, and the
//! functions that hear that it changed.

use std::cell::{Cell, RefCell};
use std::future::poll_fn;
use std::pin::Pin;
use std::task::{Poll, Waker};

use nsh_core::prelude::*;

use crate::live;

type Task = Pin<Box<dyn Future<Output = ()>>>;

/// Tasks of one instance. They run while its `run` is awaited and are dropped by [`Work::end`],
/// so a task may hold the state it changes.
#[derive(Default)]
pub struct Work {
    waiting: RefCell<Vec<Task>>,
    waker: RefCell<Option<Waker>>,
    over: Cell<bool>,
}

impl Work {
    pub fn start(&self, task: impl Future<Output = ()> + 'static) {
        if self.over.get() {
            return;
        }
        self.waiting.borrow_mut().push(Box::pin(task));
        self.wake();
    }

    /// Drops every task. Call it when the instance goes.
    pub fn end(&self) {
        self.over.set(true);
        self.wake();
    }

    fn wake(&self) {
        if let Some(waker) = self.waker.borrow().as_ref() {
            waker.wake_by_ref();
        }
    }

    /// Runs what is started until the end.
    pub async fn run(&self) {
        let mut running: Vec<Task> = Vec::new();
        poll_fn(|cx| {
            self.waker.replace(Some(cx.waker().clone()));
            loop {
                running.append(&mut self.waiting.borrow_mut());
                running.retain_mut(|task| task.as_mut().poll(cx).is_pending());
                if self.over.get() {
                    return Poll::Ready(());
                }
                if self.waiting.borrow().is_empty() {
                    return Poll::Pending;
                }
            }
        })
        .await;
        // Started by the last of them.
        self.waiting.take();
    }
}

/// The TSX functions that hear that an instance changed; they read what it is themselves. They live
/// as long as the instance: a `Stop` would go with the component that happened to make it.
#[derive(Default)]
pub struct Listeners(RefCell<Vec<Callback<()>>>);

impl Listeners {
    pub fn add(&self, listener: Callback<()>) {
        self.0.borrow_mut().push(listener);
    }

    pub fn post(&self) {
        for listener in self.0.borrow().iter() {
            live::tell(listener, ());
        }
    }
}
