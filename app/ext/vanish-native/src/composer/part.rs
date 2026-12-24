//! A piece of the composer's state that TSX hears about when it differs.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nsh_core::prelude::*;

use crate::live;

pub struct Part<T> {
    value: RefCell<T>,
    next: Cell<u64>,
    listeners: RefCell<Vec<(u64, Callback<T>)>>,
}

impl<T: Default> Default for Part<T> {
    fn default() -> Self {
        Self {
            value: RefCell::default(),
            next: Cell::new(0),
            listeners: RefCell::default(),
        }
    }
}

impl<T: JsValue + Clone + PartialEq + 'static> Part<T> {
    pub fn now(&self) -> T {
        self.value.borrow().clone()
    }

    pub fn set(&self, value: T) {
        if *self.value.borrow() == value {
            return;
        }
        for (_, listener) in self.listeners.borrow().iter() {
            live::tell(listener, value.clone());
        }
        self.value.replace(value);
    }

    pub fn on_change(self: &Rc<Self>, listener: Callback<T>) -> Stop {
        let id = self.next.get();
        self.next.set(id + 1);
        self.listeners.borrow_mut().push((id, listener));
        let part = Rc::downgrade(self);
        Stop::new(move || {
            if let Some(part) = part.upgrade() {
                part.listeners.borrow_mut().retain(|(held, _)| *held != id);
            }
        })
    }
}
