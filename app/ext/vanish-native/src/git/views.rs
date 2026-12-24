//! What TSX sees of Git: values and lists that are read again when something they depend on
//! changed. Unlike `live`'s own they work over invented repositories too.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use nsh_core::prelude::*;

use super::folders::{self, Hold, Want};
use crate::live::{ListChange, Listeners, Rows, difference};

trait View {
    fn read_again(&self);
}

thread_local! {
    static VIEWS: RefCell<Vec<Weak<dyn View>>> = const { RefCell::new(Vec::new()) };
    static READING: Cell<bool> = const { Cell::new(false) };
    static AGAIN: Cell<bool> = const { Cell::new(false) };
}

/// Lets every view compare itself with what is known now. Call it without a borrow held.
pub fn changed() {
    AGAIN.set(true);
    if READING.replace(true) {
        return;
    }
    while AGAIN.replace(false) {
        let views: Vec<Rc<dyn View>> = VIEWS.with(|views| {
            let mut views = views.borrow_mut();
            views.retain(|view| view.strong_count() > 0);
            views.iter().filter_map(Weak::upgrade).collect()
        });
        for view in views {
            view.read_again();
        }
    }
    READING.set(false);
}

/// Something read from the state of Git. `T` is what is read, `L` what TSX hears.
pub struct Held<T: 'static, L: 'static>(Rc<Inner<T, L>>);

struct Inner<T: 'static, L: 'static> {
    read: Box<dyn Fn() -> T>,
    /// The folders whose status it needs. Subscribed while somebody listens.
    wants: Box<dyn Fn() -> Vec<Want>>,
    tell: fn(&T, &T) -> Option<L>,
    last: RefCell<Option<T>>,
    listeners: Listeners<L>,
    following: RefCell<Vec<Hold>>,
}

pub type Value<T> = Held<T, T>;
pub type List<R> = Held<Rows<R>, ListChange>;

pub fn value<T: JsValue + Clone + PartialEq + 'static>(
    read: impl Fn() -> T + 'static,
    wants: impl Fn() -> Vec<Want> + 'static,
) -> Value<T> {
    held(read, wants, |old, new| (old != new).then(|| new.clone()))
}

pub fn list<R: Clone + PartialEq + 'static>(
    read: impl Fn() -> Rows<R> + 'static,
    wants: impl Fn() -> Vec<Want> + 'static,
) -> List<R> {
    held(read, wants, |old, new| {
        let change = difference(old, new);
        (change != ListChange::default()).then_some(change)
    })
}

fn held<T: 'static, L: JsValue + Clone + 'static>(
    read: impl Fn() -> T + 'static,
    wants: impl Fn() -> Vec<Want> + 'static,
    tell: fn(&T, &T) -> Option<L>,
) -> Held<T, L> {
    folders::begin();
    let inner = Rc::new(Inner {
        read: Box::new(read),
        wants: Box::new(wants),
        tell,
        last: RefCell::new(None),
        listeners: Listeners::default(),
        following: RefCell::new(Vec::new()),
    });
    let view: Weak<dyn View> = Rc::downgrade(&inner) as Weak<dyn View>;
    VIEWS.with(|views| views.borrow_mut().push(view));
    Held(inner)
}

impl<T: 'static, L: JsValue + Clone + 'static> Held<T, L> {
    fn with<O>(&self, look: impl FnOnce(&T) -> O) -> O {
        let known = self.0.last.borrow_mut().take();
        let known = known.unwrap_or_else(|| (self.0.read)());
        let seen = look(&known);
        self.0.last.replace(Some(known));
        seen
    }

    /// Calls `listener` with each later change until the returned function is called.
    pub fn on_change(&self, listener: Callback<L>) -> Stop {
        self.with(|_| ());
        let inner = self.0.clone();
        let first = inner.listeners.is_empty();
        let id = inner.listeners.add(listener);
        if first {
            inner.read_again();
        }
        Stop::new(move || {
            inner.listeners.remove(id);
            if inner.listeners.is_empty() {
                // Out of the borrow first: the last holder ends a subscription.
                let ended = inner.following.take();
                drop(ended);
            }
        })
    }
}

/// Keeps a listener of [`hear`]; dropping it stops it.
#[must_use]
pub struct Hearing {
    _view: Rc<dyn View>,
}

struct Ear<T> {
    look: Box<dyn Fn() -> T>,
    last: RefCell<T>,
    hear: Box<dyn Fn()>,
}

impl<T: PartialEq> View for Ear<T> {
    fn read_again(&self) {
        let now = (self.look)();
        if *self.last.borrow() != now {
            self.last.replace(now);
            (self.hear)();
        }
    }
}

/// Calls `hear` whenever `look` gives something else than before.
pub fn hear<T: PartialEq + 'static>(
    look: impl Fn() -> T + 'static,
    hear: impl Fn() + 'static,
) -> Hearing {
    let view: Rc<dyn View> = Rc::new(Ear {
        last: RefCell::new(look()),
        look: Box::new(look),
        hear: Box::new(hear),
    });
    VIEWS.with(|views| views.borrow_mut().push(Rc::downgrade(&view)));
    Hearing { _view: view }
}

impl<T: Clone + JsValue + 'static> Value<T> {
    /// The value as TSX last heard it, or read now.
    pub fn now(&self) -> T {
        self.with(Clone::clone)
    }
}

impl<R: Clone + 'static> List<R> {
    pub fn keys(&self) -> Vec<SharedString> {
        self.with(|rows| rows.keys().cloned().collect())
    }

    pub fn row(&self, key: &str) -> Option<R> {
        self.with(|rows| rows.get(key).cloned())
    }
}

impl<T: 'static, L: JsValue + Clone + 'static> Inner<T, L> {
    fn follow(&self) {
        let wants = (self.wants)();
        let same = {
            let now = self.following.borrow();
            now.len() == wants.len() && now.iter().zip(&wants).all(|(now, want)| now.serves(want))
        };
        if !same {
            // The new ones first, so that a subscription both need goes on.
            let next = wants.into_iter().map(folders::follow).collect();
            let ended = self.following.replace(next);
            drop(ended);
        }
    }
}

impl<T: 'static, L: JsValue + Clone + 'static> View for Inner<T, L> {
    fn read_again(&self) {
        if self.listeners.is_empty() {
            self.last.take();
            return;
        }
        self.follow();
        let next = (self.read)();
        let change = self
            .last
            .borrow()
            .as_ref()
            .and_then(|last| (self.tell)(last, &next));
        self.last.replace(Some(next));
        if let Some(change) = change {
            self.listeners.post(&change);
        }
    }
}
