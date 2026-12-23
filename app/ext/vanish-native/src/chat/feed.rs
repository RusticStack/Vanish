//! The rows of one open chat and what changed in them.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use nsh_core::prelude::*;
use vanish_contracts::OrchestrationV2ThreadProjection;
use vanish_timeline::{ChatContext, Row, Settings, Timeline, Update, View};

use super::rows::{self, ChatRow};

/// Keys put in place of others.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct Splice {
    /// Where, after the splices before this one.
    pub at: u32,
    /// How many keys go.
    pub removed: u32,
    /// The keys that come.
    pub keys: Vec<SharedString>,
}

/// How a list differs from what TSX has.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ListChange {
    /// Applied one after another.
    pub splices: Vec<Splice>,
    /// Keys that stay and whose row reads differently.
    pub changed: Vec<SharedString>,
}

struct Listeners {
    next: Cell<u64>,
    all: RefCell<Vec<(u64, Callback<ListChange>)>>,
}

struct Open {
    timeline: Timeline,
    view: View,
    /// The rows as TSX has them.
    rows: Vec<Arc<Row>>,
    by_key: HashMap<Arc<str>, usize>,
}

impl Open {
    fn new() -> Self {
        let settings = Settings::default();
        // UTC always exists, so only a bug in the time zone data can end up here.
        let timeline = Timeline::new(settings).unwrap_or_else(|error| panic!("{error}"));
        Self {
            timeline,
            view: View::default(),
            rows: Vec::new(),
            by_key: HashMap::new(),
        }
    }

    /// Takes over what the timeline changed and says it in keys.
    fn applied(&mut self, update: &Update) -> ListChange {
        let key = |row: &Arc<Row>| SharedString::from(row.key.to_string());
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let mut splices: Vec<Splice> = Vec::new();
        for &at in update.removed.iter().rev() {
            match splices.last_mut() {
                Some(last) if last.at == count(at + 1) => {
                    last.at = count(at);
                    last.removed += 1;
                }
                _ => splices.push(Splice {
                    at: count(at),
                    removed: 1,
                    keys: Vec::new(),
                }),
            }
        }
        let removals = splices.len();
        let rows = self.timeline.rows();
        for &at in &update.inserted {
            let Some(row) = rows.get(at) else { continue };
            match splices[removals..].last_mut() {
                Some(last) if last.at as usize + last.keys.len() == at => last.keys.push(key(row)),
                _ => splices.push(Splice {
                    at: count(at),
                    removed: 0,
                    keys: vec![key(row)],
                }),
            }
        }
        let changed = update.changed.iter().filter_map(|&at| rows.get(at));
        let changed = changed.map(key).collect();
        self.rows = rows.to_vec();
        if !splices.is_empty() {
            let keys = self.rows.iter().enumerate();
            self.by_key = keys.map(|(at, row)| (row.key.clone(), at)).collect();
        }
        ListChange { splices, changed }
    }
}

/// The conversation of one chat while a screen shows it.
#[class]
pub struct ChatFeed {
    open: Rc<RefCell<Open>>,
    listeners: Rc<Listeners>,
}

#[class]
impl ChatFeed {
    /// A chat from the server's snapshot of it instead of a live one: for tests and pictures.
    pub fn sample(json: String) -> Result<ChatFeed, String> {
        let projection: OrchestrationV2ThreadProjection =
            serde_json::from_str(&json).map_err(|error| error.to_string())?;
        let feed = Self::empty();
        {
            let mut open = feed.open.borrow_mut();
            let update = open.timeline.load(
                projection.visible_turn_items.clone(),
                ChatContext::from_projection(&projection),
            );
            open.applied(&update);
        }
        Ok(feed)
    }

    /// Every key, in order.
    pub fn keys(&self) -> Vec<SharedString> {
        let open = self.open.borrow();
        let keys = open.rows.iter();
        keys.map(|row| SharedString::from(row.key.to_string()))
            .collect()
    }

    /// The row under a key.
    pub fn row(&self, key: String) -> Option<ChatRow> {
        let open = self.open.borrow();
        let at = *open.by_key.get(key.as_str())?;
        open.rows.get(at).map(|row| rows::row(row))
    }

    /// Opens or closes a finished turn, an attempt or a group of tool calls.
    pub fn toggle(&self, id: String) {
        self.change(|open| {
            let sets = if open.rows.iter().any(|row| matches!(&row.kind, vanish_timeline::RowKind::TurnFold(fold) if *fold.fold_id == *id)) {
                &mut open.view.expanded_run_ids
            } else {
                &mut open.view.expanded_group_ids
            };
            if !sets.remove(&id) {
                sets.insert(id);
            }
            let view = open.view.clone();
            open.timeline.set_view(view)
        });
    }

    /// Text added to a streaming answer of a sample.
    pub fn append(&self, item: String, text: String) {
        self.change(|open| open.timeline.append_text(&item, &text));
    }

    /// A turn item of a sample added or replaced, as the protocol sends it.
    pub fn upsert(&self, json: String) -> Result<(), String> {
        let item = serde_json::from_str(&json).map_err(|error| error.to_string())?;
        self.change(|open| open.timeline.upsert_item(item));
        Ok(())
    }

    /// Calls `listener` with each later change until the returned function is called.
    pub fn on_change(&self, listener: Callback<ListChange>) -> Stop {
        let id = self.listeners.next.get();
        self.listeners.next.set(id + 1);
        self.listeners.all.borrow_mut().push((id, listener));
        let listeners = Rc::downgrade(&self.listeners);
        Stop::new(move || {
            if let Some(listeners) = listeners.upgrade() {
                listeners.all.borrow_mut().retain(|(held, _)| *held != id);
            }
        })
    }

    fn empty() -> ChatFeed {
        ChatFeed {
            open: Rc::new(RefCell::new(Open::new())),
            listeners: Rc::new(Listeners {
                next: Cell::new(0),
                all: RefCell::new(Vec::new()),
            }),
        }
    }

    fn change(&self, how: impl FnOnce(&mut Open) -> Update) {
        let change = {
            let mut open = self.open.borrow_mut();
            let update = how(&mut open);
            if update.is_empty() {
                return;
            }
            open.applied(&update)
        };
        for (_, listener) in self.listeners.all.borrow().iter() {
            listener.post(change.clone());
        }
    }
}
