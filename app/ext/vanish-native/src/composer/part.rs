//! A piece of the composer's state that TSX reads again when it differs.

use std::cell::RefCell;
use std::rc::Rc;

use nsh_core::prelude::*;

use crate::live::Listeners;

#[derive(Default)]
pub struct Part<T> {
    value: RefCell<T>,
    listeners: Listeners<()>,
}

impl<T: Clone + PartialEq> Part<T> {
    pub fn now(&self) -> T {
        self.value.borrow().clone()
    }

    pub fn set(&self, value: T) {
        if *self.value.borrow() != value {
            self.value.replace(value);
            self.listeners.post(&());
        }
    }

    pub fn on_change(self: &Rc<Self>, listener: Callback<()>) -> Stop
    where
        T: 'static,
    {
        let id = self.listeners.add(listener);
        let part = Rc::downgrade(self);
        Stop::new(move || {
            if let Some(part) = part.upgrade() {
                part.listeners.remove(id);
            }
        })
    }
}
