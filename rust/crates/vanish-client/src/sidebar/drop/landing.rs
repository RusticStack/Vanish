//! What a slot between two rows means: its section, its group, and the rows around it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::super::model::{List, RowBody, Section};
use super::super::world::{Index, World};
use super::{ACTIVE_LABEL, Drag, PINNED_LABEL};

/// The list as a drag sees it. Unlike the rows it has a mark where each section starts, and the
/// threads that a closed group hides.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Item<'a> {
    Start(Section),
    Heading {
        key: Arc<str>,
        section: Section,
        group: &'a str,
    },
    Thread {
        /// None for a thread its closed group hides.
        key: Option<Arc<str>>,
        section: Section,
        thread: Index,
        group: Option<&'a str>,
    },
}

impl<'a> Item<'a> {
    fn group(&self) -> Option<&'a str> {
        match self {
            Self::Start(_) => None,
            Self::Heading { group, .. } => Some(group),
            Self::Thread { group, .. } => *group,
        }
    }

    fn thread(&self) -> Option<Index> {
        match self {
            Self::Thread { thread, .. } => Some(*thread),
            _ => None,
        }
    }

    fn is_loose(&self) -> bool {
        matches!(self, Self::Thread { group: None, .. })
    }

    fn is_hidden(&self) -> bool {
        matches!(self, Self::Thread { key: None, .. })
    }

    pub(super) fn key(&self) -> Option<&Arc<str>> {
        match self {
            Self::Start(_) => None,
            Self::Heading { key, .. } => Some(key),
            Self::Thread { key, .. } => key.as_ref(),
        }
    }

    pub(super) fn is_row(&self, row: &str) -> bool {
        self.key().is_some_and(|key| **key == *row)
    }

    /// Whether it is a row of a section, not the mark where that starts.
    pub(super) fn is_in(&self, wanted: Section) -> bool {
        match self {
            Self::Start(_) => false,
            Self::Heading { section, .. } | Self::Thread { section, .. } => *section == wanted,
        }
    }
}

fn is_member(item: Option<&Item>, group: &str) -> bool {
    matches!(item, Some(Item::Thread { group: Some(own), .. }) if *own == group)
}

pub(super) fn items<'a>(world: &World, list: &'a List) -> Vec<Item<'a>> {
    let mut visible: HashMap<Index, Arc<str>> = HashMap::new();
    for row in &list.rows {
        if let RowBody::Thread(thread) = &row.body
            && let Some(index) = world.find(&thread.chat)
        {
            visible.insert(index, row.key.clone());
        }
    }
    let headings: HashSet<(Section, &str)> = (list.rows.iter())
        .filter_map(|row| match &row.body {
            RowBody::Group(group) => Some((group.section, &*group.group)),
            _ => None,
        })
        .collect();
    let mut own: [Vec<Item>; 5] = Default::default();
    let mut shelves = [false; 5];
    for row in &list.rows {
        match &row.body {
            RowBody::Thread(thread)
                if (thread.group.as_ref())
                    .is_none_or(|group| !headings.contains(&(thread.section, &**group))) =>
            {
                if let Some(index) = world.find(&thread.chat) {
                    own[thread.section as usize].push(Item::Thread {
                        key: Some(row.key.clone()),
                        section: thread.section,
                        thread: index,
                        group: None,
                    });
                }
            }
            RowBody::Group(group) => {
                let section = &mut own[group.section as usize];
                section.push(Item::Heading {
                    key: row.key.clone(),
                    section: group.section,
                    group: &group.group,
                });
                for index in group.members.iter().filter_map(|chat| world.find(chat)) {
                    section.push(Item::Thread {
                        key: visible.get(&index).cloned(),
                        section: group.section,
                        thread: index,
                        group: Some(&group.group),
                    });
                }
            }
            RowBody::Shelf(shelf) => shelves[shelf.section as usize] = true,
            _ => {}
        }
    }
    let mut items = Vec::new();
    for (section, own) in [
        Section::Pinned,
        Section::Active,
        Section::Working,
        Section::Snoozed,
        Section::Settled,
    ]
    .into_iter()
    .zip(own)
    {
        let is_always_there = matches!(section, Section::Pinned | Section::Active);
        if is_always_there || shelves[section as usize] {
            items.push(Item::Start(section));
            items.extend(own);
        }
    }
    items
}

/// What a drop at one slot gives.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Landing<'a> {
    /// The dragged thread; None for a group.
    pub thread: Option<Index>,
    /// The dragged group.
    pub heading: Option<Arc<str>>,
    pub from: Section,
    pub section: Section,
    /// The threads of both sections as the drop orders them.
    pub pinned: Vec<Index>,
    pub active: Vec<Index>,
    /// The group whose heading it stands under, before and after the drop.
    pub own: Option<&'a str>,
    pub group: Option<&'a str>,
    /// The threads whose keys the new keys lie between; an open end is None. Set when the section
    /// lists a group: a group has the place of its first member, so the rows next to the slot are
    /// not always the ones that count.
    pub bounds: Option<(Option<Index>, Option<Index>)>,
    /// The member that becomes first in the group the thread leaves or moves down in.
    pub heir: Option<Index>,
    /// The members above it in the group it ends in.
    pub above: Option<Vec<Index>>,
    /// The row keeps its place and its group.
    pub stays: bool,
    /// The visible row after the slot.
    pub next: Option<Arc<str>>,
}

/// The slot the pointer means, then what it gives.
pub(super) fn landing<'a>(items: &[Item<'a>], drag: Drag) -> Option<Landing<'a>> {
    let row = |key: &str| items.iter().position(|item| item.is_row(key));
    let start = |section| items.iter().position(|item| *item == Item::Start(section));
    let from = row(drag.dragged)?;
    let over = match drag.over {
        PINNED_LABEL => start(Section::Pinned),
        ACTIVE_LABEL => start(Section::Active),
        "shelf:working" => start(Section::Working),
        "shelf:snoozed" => start(Section::Snoozed),
        "shelf:settled" | "shelf:settled:more" => start(Section::Settled),
        key => row(key),
    }?;
    let end = block_end(items, from);
    if (from..end).contains(&over) {
        return None;
    }
    let is_down = over > from;
    let after = over + 1;
    let slot = match &items[over] {
        Item::Start(Section::Pinned) => after,
        Item::Start(Section::Active) if drag.lower => after,
        // A shelf's header takes what comes from above; from below it ends the list above it.
        Item::Start(Section::Working | Section::Snoozed | Section::Settled) if is_down => after,
        Item::Start(_) => over,
        Item::Heading { .. } => over + usize::from(drag.lower),
        Item::Thread { .. } if !drag.lower => over,
        Item::Thread { group, .. } => {
            // Under the row a closed group still shows, past the rows it hides.
            let hidden = items[after..].iter().take_while(|item| {
                group.is_some_and(|group| item.is_hidden() && is_member(Some(item), group))
            });
            after + hidden.count()
        }
    };
    let at = if slot >= end {
        slot - (end - from)
    } else {
        slot
    };
    land(items, from, at, is_down)
}

/// The end of what moves with a row: a heading takes its members along.
fn block_end(items: &[Item], from: usize) -> usize {
    let mut end = from + 1;
    if let Item::Heading { group, .. } = &items[from] {
        while is_member(items.get(end), group) {
            end += 1;
        }
    }
    end
}

/// Puts the row `from` at `at`, counted without it.
pub(super) fn land<'a>(
    items: &[Item<'a>],
    from: usize,
    mut at: usize,
    is_down: bool,
) -> Option<Landing<'a>> {
    let dragged = &items[from];
    let end = block_end(items, from);
    let block = &items[from..end];
    let rest: Vec<&Item> = items[..from].iter().chain(&items[end..]).collect();
    let is_heading = matches!(dragged, Item::Heading { .. });
    if is_heading
        && let Some(host) = at.checked_sub(1).and_then(|prior| rest.get(prior)?.group())
        && is_member(rest.get(at).copied(), host)
    {
        // A group never lands inside another one.
        if is_down {
            while is_member(rest.get(at).copied(), host) {
                at += 1;
            }
        } else {
            while at > 0 && is_member(Some(rest[at - 1]), host) {
                at -= 1;
            }
            at = at.saturating_sub(1);
        }
    }
    let moved: Vec<&Item> = (rest[..at].iter().copied())
        .chain(block)
        .chain(rest[at..].iter().copied())
        .collect();
    let section_at = |slot: usize| {
        moved[..slot].iter().rev().find_map(|item| match item {
            Item::Start(section) => Some(*section),
            _ => None,
        })
    };
    let section = section_at(at).unwrap_or(Section::Pinned);
    let own_section = match dragged {
        Item::Start(_) => return None,
        Item::Heading { section, .. } | Item::Thread { section, .. } => *section,
    };
    if matches!(section, Section::Working | Section::Snoozed)
        || (is_heading && (section != own_section || section == Section::Settled))
    {
        return None;
    }

    let after_block = at + block.len();
    let before = at.checked_sub(1).map(|slot| moved[slot]);
    let after = moved.get(after_block).copied();
    let own = dragged.group();
    let group = if is_heading || section == Section::Settled {
        own
    } else {
        match before {
            Some(Item::Heading { group, .. }) => Some(*group),
            Some(Item::Thread {
                group: Some(group), ..
            }) if is_member(after, group) || Some(*group) == own => Some(*group),
            _ => None,
        }
    };
    if section == Section::Active && crosses_groups(&moved, at, after_block, group) {
        return None;
    }

    let threads_of = |wanted: Section| {
        let mut current = Section::Pinned;
        let mut threads = Vec::new();
        for item in &moved {
            match item {
                Item::Start(section) => current = *section,
                _ if current == wanted => threads.extend(item.thread()),
                _ => {}
            }
        }
        threads
    };
    let joins = group.filter(|_| !is_heading);
    let heir = own
        .filter(|_| !is_heading)
        .filter(|own| {
            let is_first = from > 0 && matches!(items[from - 1], Item::Heading { .. });
            let stays_first = group == Some(*own) && matches!(before, Some(Item::Heading { .. }));
            is_first && is_member(items.get(end), own) && !stays_first
        })
        .and_then(|_| items[end].thread());
    let lists_group = own.is_some() || {
        let mut current = Section::Pinned;
        moved.iter().any(|item| match item {
            Item::Start(section) => {
                current = *section;
                false
            }
            Item::Heading { .. } => current == section,
            Item::Thread { .. } => false,
        })
    };
    let bounds = (lists_group && section != Section::Settled).then(|| {
        let lead = |slot, step| lead(&moved, slot, step, section, group.is_some());
        match joins {
            Some(group) => (
                match before {
                    Some(Item::Thread { thread, .. }) => Some(*thread),
                    _ => at.checked_sub(2).and_then(|slot| lead(slot, Step::Up)),
                },
                after
                    .filter(|after| is_member(Some(after), group))
                    .and_then(Item::thread),
            ),
            None => (
                at.checked_sub(1).and_then(|slot| lead(slot, Step::Up)),
                lead(after_block, Step::Down),
            ),
        }
    });
    let above = joins.map(|group| {
        let mut top = at;
        while top > 0 && is_member(Some(moved[top - 1]), group) {
            top -= 1;
        }
        (moved[top..at].iter())
            .filter_map(|item| item.thread())
            .collect()
    });
    // The settled list goes by time: what is settled now comes first.
    let shown_after = if section == Section::Settled {
        let start = moved
            .iter()
            .position(|item| **item == Item::Start(Section::Settled));
        start.map_or(moved.len(), |start| start + 1)
    } else {
        after_block
    };
    let next = moved[shown_after..]
        .iter()
        .take_while(|item| !matches!(item, Item::Start(_)))
        .find(|item| !item.is_hidden() && **item != dragged)
        .and_then(|item| item.key().cloned());
    Some(Landing {
        thread: dragged.thread(),
        heading: dragged.key().filter(|_| is_heading).cloned(),
        from: own_section,
        section,
        pinned: threads_of(Section::Pinned),
        active: threads_of(Section::Active),
        own,
        group,
        bounds,
        heir,
        above,
        stays: at == from && group == own,
        next,
    })
}

/// Active lists groups before threads without one, so no row lands on the other side of that line.
fn crosses_groups(moved: &[&Item], at: usize, after_block: usize, group: Option<&str>) -> bool {
    if group.is_some() {
        return at > 0 && moved[at - 1].is_loose();
    }
    let below = &moved[after_block..];
    let next = below.iter().enumerate().find(|(slot, item)| match item {
        // A heading that lost its only thread to this drag goes away.
        Item::Heading { group, .. } => is_member(below.get(slot + 1).copied(), group),
        _ => true,
    });
    matches!(next, Some((_, item)) if !matches!(item, Item::Start(_)) && !item.is_loose())
}

#[derive(Clone, Copy)]
enum Step {
    Up,
    Down,
}

/// The thread whose key gives the place of the row at `slot`: its own, or its group's first. Rows
/// that do not count are passed over in the direction of `step`.
fn lead(
    moved: &[&Item],
    mut slot: usize,
    step: Step,
    section: Section,
    in_group: bool,
) -> Option<Index> {
    loop {
        let item = moved.get(slot)?;
        if matches!(item, Item::Start(_)) {
            return None;
        }
        // In Active a group lies between groups and a thread without one between its own kind.
        let counts = section != Section::Active || item.is_loose() != in_group;
        if counts {
            let Some(group) = item.group() else {
                return item.thread();
            };
            let mut first = slot;
            while first > 0 && is_member(Some(moved[first - 1]), group) {
                first -= 1;
            }
            if matches!(item, Item::Heading { .. }) {
                first += 1;
            }
            let member = moved.get(first).copied();
            if is_member(member, group) {
                return member.and_then(Item::thread);
            }
        }
        slot = match step {
            Step::Up => slot.checked_sub(1)?,
            Step::Down => slot + 1,
        };
    }
}
