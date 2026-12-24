//! The order inside each section (`threadSort.ts`, `threadInbox.ts`, `threadGroups.ts`).

use std::cmp::{Ordering, Reverse};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use super::collate;
use super::model::Millis;
use super::order_key::implied;
use super::thread::{Thread, millis};
use super::world::{Index, World};

/// A place in Pinned or Active, compared as text.
#[derive(Debug, Clone)]
pub(crate) enum Key<'a> {
    /// Where a person put it.
    Saved(&'a str),
    /// From a time.
    Implied([u8; 12]),
    /// Just below another member of its group.
    Below(String),
}

impl Key<'_> {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Saved(key) => key.as_bytes(),
            Self::Implied(key) => key,
            Self::Below(key) => key.as_bytes(),
        }
    }

    pub fn into_text(self) -> String {
        match self {
            Self::Saved(key) => key.to_owned(),
            Self::Implied(key) => key.iter().map(|digit| *digit as char).collect(),
            Self::Below(key) => key,
        }
    }

    fn below(&self) -> Self {
        let mut key = String::with_capacity(self.bytes().len() + 1);
        key.extend(self.bytes().iter().map(|digit| *digit as char));
        key.push('n');
        Self::Below(key)
    }

    /// Its first letters as a number: most comparisons need no more.
    fn prefix(&self) -> u64 {
        let mut prefix = [0; 8];
        for (to, from) in prefix.iter_mut().zip(self.bytes()) {
            *to = *from;
        }
        u64::from_be_bytes(prefix)
    }
}

impl PartialEq for Key<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.bytes() == other.bytes()
    }
}

impl Eq for Key<'_> {}

impl PartialOrd for Key<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Key<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.bytes().cmp(other.bytes())
    }
}

fn by_identity(world: &World, left: Index, right: Index) -> Ordering {
    let (a, b) = (&world.threads[left], &world.threads[right]);
    collate::compare(a.shell.id.as_str(), b.shell.id.as_str()).then_with(|| {
        let key = |thread: &Thread| world.servers[thread.server].key.as_str();
        collate::compare(key(a), key(b))
    })
}

fn group_id<'a>(world: &World<'a>, index: Index) -> Option<&'a str> {
    world.threads[index].group.map(|group| group.id.as_str())
}

/// The members of each group in list order, by group id.
fn groups<'a>(world: &World<'a>, list: &[Index]) -> HashMap<&'a str, Vec<Index>> {
    let mut groups: HashMap<&str, Vec<Index>> = HashMap::new();
    for &index in list {
        if let Some(group) = group_id(world, index) {
            groups.entry(group).or_default().push(index);
        }
    }
    groups
}

/// Lists the members of a group together, at the place of the highest. With `groups_first` the
/// groups also come before every thread without one.
pub(crate) fn gather_groups(world: &World, list: &mut Vec<Index>, groups_first: bool) {
    let mut groups = groups(world, list);
    if groups.is_empty() {
        return;
    }
    let mut result = Vec::with_capacity(list.len());
    let mut rest = Vec::new();
    for &index in &*list {
        match group_id(world, index) {
            Some(group) => result.extend(groups.remove(group).unwrap_or_default()),
            None if groups_first => rest.push(index),
            None => result.push(index),
        }
    }
    result.extend(rest);
    *list = result;
}

/// Moves the active members of a group with a pinned member to Pinned.
pub(crate) fn follow_pinned_groups(
    world: &World,
    pinned: &mut Vec<Index>,
    active: &mut Vec<Index>,
) {
    let groups: HashSet<&str> = pinned
        .iter()
        .filter_map(|&index| group_id(world, index))
        .collect();
    if groups.is_empty() {
        return;
    }
    active.retain(|&index| {
        let follows = group_id(world, index).is_some_and(|group| groups.contains(group));
        if follows {
            pinned.push(index);
        }
        !follows
    });
}

/// How the members of a group find their keys.
struct Places<'a, 'f> {
    /// The place someone gave a thread. The first member is asked with the time its group formed.
    own: &'f dyn Fn(Index, Option<Millis>) -> Option<Key<'a>>,
    /// The place of a first member nobody moved.
    first: &'f dyn Fn(Index, Millis) -> Option<Key<'a>>,
    /// When a thread got its own place.
    moved_at: &'f dyn Fn(Index) -> Millis,
}

/// Keys that hold each group at its first member's place. A member without a place of its own
/// lists below the members made before it and those moved before it was made, so a later move
/// does not drag it along. `context` adds members of other sections: one that leaves this list
/// moves nothing.
fn group_keys<'a>(
    world: &World<'a>,
    list: &[Index],
    context: &[Index],
    places: &Places<'a, '_>,
) -> HashMap<Index, Option<Key<'a>>> {
    let mut keys = HashMap::new();
    let listed: HashSet<Index> = list
        .iter()
        .copied()
        .filter(|&index| world.threads[index].group.is_some())
        .collect();
    if listed.is_empty() {
        return keys;
    }
    let mut rows: Vec<Index> = context.iter().chain(list).copied().collect();
    rows.sort_unstable();
    rows.dedup();
    let created = |index: Index| world.threads[index].created();
    for mut members in groups(world, &rows).into_values() {
        if !members.iter().any(|index| listed.contains(index)) {
            continue;
        }
        members.sort_unstable_by(|&left, &right| {
            created(left)
                .cmp(&created(right))
                .then_with(|| by_identity(world, left, right))
        });
        let formed_at = members
            .get(1)
            .map_or(Millis::MAX, |&second| created(second));
        let own: Vec<Option<Key>> = members
            .iter()
            .enumerate()
            .map(|(at, &index)| (places.own)(index, (at == 0).then_some(formed_at)))
            .collect();
        let first = own[0]
            .clone()
            .or_else(|| (places.first)(members[0], formed_at));
        let mut floor = if own[0].is_some() {
            own.iter().flatten().min().cloned()
        } else {
            first.clone()
        };
        for (at, &index) in members.iter().enumerate() {
            let key = if at == 0 { &first } else { &own[at] };
            let key = key.clone().or_else(|| {
                let above = members
                    .iter()
                    .zip(&own)
                    .filter(|(row, _)| (places.moved_at)(**row) < created(index))
                    .filter_map(|(_, key)| key.as_ref())
                    .max();
                let base = floor.as_ref().max(above);
                floor = base.map(Key::below);
                floor.clone()
            });
            if listed.contains(&index) {
                keys.insert(index, key);
            }
        }
    }
    keys
}

fn sort_by_keys<'k>(world: &World, list: &mut Vec<Index>, key: impl Fn(Index) -> Key<'k>) {
    let mut keyed: Vec<(u64, Key, Index)> = list
        .iter()
        .map(|&index| {
            let key = key(index);
            (key.prefix(), key, index)
        })
        .collect();
    keyed.sort_unstable_by(|left, right| {
        (left.0.cmp(&right.0))
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| by_identity(world, left.2, right.2))
    });
    list.clear();
    list.extend(keyed.into_iter().map(|(_, _, index)| index));
}

/// Pins with a key by their key, then the others, newest first.
pub(crate) fn sort_pinned(world: &World, list: &mut Vec<Index>) {
    if list.len() < 2 {
        return;
    }
    fn saved<'a>(thread: &Thread<'a>) -> Option<Key<'a>> {
        let key = thread.shell.pin_order_key.as_ref()?.as_deref()?;
        Some(Key::Saved(key))
    }
    let own = |index: Index, _: Option<Millis>| saved(&world.threads[index]);
    let first = |index: Index, _: Millis| saved(&world.threads[index]);
    let mut members = group_keys(
        world,
        list,
        &[],
        &Places {
            own: &own,
            first: &first,
            moved_at: &|_| Millis::MIN,
        },
    );
    let mut keys = HashMap::with_capacity(list.len());
    let mut keyless = Vec::new();
    list.retain(|&index| {
        let key = match members.remove(&index) {
            Some(key) => key,
            None => saved(&world.threads[index]),
        };
        match key {
            Some(key) => {
                keys.insert(index, key);
                true
            }
            None => {
                keyless.push(index);
                false
            }
        }
    });
    sort_by_keys(world, list, |index| {
        keys.get(&index).cloned().unwrap_or(Key::Saved(""))
    });
    // A group's members without a key list oldest first, at the place of the oldest.
    let mut group_times: HashMap<&str, Millis> = HashMap::new();
    for &index in &keyless {
        if let Some(group) = group_id(world, index) {
            let created = world.threads[index].created();
            let time = group_times.entry(group).or_insert(created);
            *time = created.min(*time);
        }
    }
    let place = |index: Index| {
        group_id(world, index)
            .and_then(|group| group_times.get(group).copied())
            .unwrap_or_else(|| world.threads[index].created())
    };
    keyless.sort_by(|&left, &right| {
        let group = |index| group_id(world, index).unwrap_or("");
        let created = |index: Index| world.threads[index].created();
        (place(right).cmp(&place(left)))
            .then_with(|| collate::compare(group(left), group(right)))
            .then_with(|| created(left).cmp(&created(right)))
            .then_with(|| by_identity(world, left, right))
    });
    list.append(&mut keyless);
}

/// How Active places a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActiveOrder {
    /// By its key, or when it was made or reopened.
    Placed,
    /// With the Working shelf: a thread goes to the top when it comes back from work.
    Inbox,
}

impl ActiveOrder {
    fn anchor(thread: &Thread) -> Millis {
        thread
            .created()
            .max(millis(thread.shell.unsettled_at.flatten()).unwrap_or(0))
    }

    /// When its last run was asked for or ended.
    fn returned(thread: &Thread) -> Millis {
        let run = thread.run;
        let requested = run.and_then(|run| run.requested).unwrap_or(0);
        let completed = run.and_then(|run| run.completed).unwrap_or(0);
        requested.max(completed)
    }

    /// The place someone gave a thread, while nothing newer than it undoes it.
    fn arranged<'a>(self, thread: &Thread<'a>, since: Millis) -> Option<Key<'a>> {
        /// Two servers' clocks can differ this much.
        const SKEW: Millis = 60_000;
        let key = thread.shell.active_order_key.as_ref()?.as_deref()?;
        if self == Self::Placed {
            return Some(Key::Saved(key));
        }
        let ordered_at = millis(thread.shell.active_order_at.flatten())?;
        if since > ordered_at {
            return None;
        }
        // A key made above the first row can lie years ahead; a later return must still beat it.
        let top = Key::Implied(implied(ordered_at + SKEW));
        Some(Key::Saved(key).max(top))
    }

    fn key<'a>(self, thread: &Thread<'a>) -> Key<'a> {
        let mut since = Self::anchor(thread);
        if self == Self::Inbox {
            since = since.max(Self::returned(thread));
        }
        self.arranged(thread, since)
            .unwrap_or_else(|| Key::Implied(implied(since)))
    }

    /// The time that places a group's first member: what happened before the group formed.
    fn placed_at(self, thread: &Thread, formed_at: Option<Millis>) -> Millis {
        let anchor = Self::anchor(thread);
        match formed_at {
            // Only the latest run is known. One after the group formed hides the return before
            // it, so the time the group formed stands in.
            Some(formed_at) if self == Self::Inbox => {
                anchor.max(Self::returned(thread).min(formed_at))
            }
            _ => anchor,
        }
    }
}

/// The key each active thread sorts by. `context` holds every listed thread.
pub(crate) fn active_keys<'a>(
    world: &World<'a>,
    list: &[Index],
    context: &[Index],
    order: ActiveOrder,
) -> HashMap<Index, Key<'a>> {
    let mut members = active_group_keys(world, list, context, order);
    list.iter()
        .map(|&index| {
            let key = members.remove(&index).flatten();
            (
                index,
                key.unwrap_or_else(|| order.key(&world.threads[index])),
            )
        })
        .collect()
}

fn active_group_keys<'a>(
    world: &World<'a>,
    list: &[Index],
    context: &[Index],
    order: ActiveOrder,
) -> HashMap<Index, Option<Key<'a>>> {
    let arranged = |index: Index, formed_at: Option<Millis>| {
        let thread = &world.threads[index];
        order.arranged(thread, order.placed_at(thread, formed_at))
    };
    let first = |index: Index, formed_at: Millis| {
        arranged(index, Some(formed_at)).or_else(|| {
            let at = order.placed_at(&world.threads[index], Some(formed_at));
            Some(Key::Implied(implied(at)))
        })
    };
    let moved_at = |index: Index| {
        // A key without a time is older than every member.
        millis(world.threads[index].shell.active_order_at.flatten()).unwrap_or(Millis::MIN)
    };
    group_keys(
        world,
        list,
        context,
        &Places {
            own: &arranged,
            first: &first,
            moved_at: &moved_at,
        },
    )
}

pub(crate) fn sort_active(
    world: &World,
    list: &mut Vec<Index>,
    context: &[Index],
    order: ActiveOrder,
) {
    if list.len() < 2 {
        return;
    }
    let members = active_group_keys(world, list, context, order);
    sort_by_keys(world, list, |index| {
        members
            .get(&index)
            .cloned()
            .flatten()
            .unwrap_or_else(|| order.key(&world.threads[index]))
    });
}

/// By the user's last message, newest first.
pub(crate) fn sort_by_send(world: &World, list: &mut [Index]) {
    let sent = |index: Index| {
        let thread = &world.threads[index];
        let sent = match thread.shell.latest_user_authored_message_at {
            Some(at) => millis(at),
            None => thread.run.and_then(|run| run.requested),
        };
        thread.created().max(sent.unwrap_or(0))
    };
    sort_by_time(world, list, |index| Reverse(sent(index)), by_identity);
}

/// The next to wake first.
pub(crate) fn sort_snoozed(world: &World, list: &mut [Index]) {
    list.sort_by_cached_key(|&index| world.threads[index].snoozed_until());
}

/// Last settled first. Only the first `wanted` rows end up in order.
pub(crate) fn sort_settled(world: &World, list: &mut [Index], wanted: usize) {
    let mut timed: Vec<(Reverse<Millis>, Index)> = list
        .iter()
        .map(|&index| (Reverse(world.threads[index].settled_time()), index))
        .collect();
    let order = |left: &(Reverse<Millis>, Index), right: &(Reverse<Millis>, Index)| {
        let id = |index: Index| world.threads[index].shell.id.as_str();
        (left.0.cmp(&right.0))
            .then_with(|| id(left.1).cmp(id(right.1)))
            .then_with(|| left.1.cmp(&right.1))
    };
    let mut head = timed.as_mut_slice();
    if wanted == 0 {
        return;
    }
    if wanted < head.len() {
        head.select_nth_unstable_by(wanted - 1, order);
        head = &mut head[..wanted];
    }
    head.sort_unstable_by(order);
    for (to, (_, index)) in list.iter_mut().zip(timed) {
        *to = index;
    }
}

fn sort_by_time<K: Ord + Copy + Hash>(
    world: &World,
    list: &mut [Index],
    time: impl Fn(Index) -> K,
    ties: impl Fn(&World, Index, Index) -> Ordering,
) {
    let mut timed: Vec<(K, Index)> = list.iter().map(|&index| (time(index), index)).collect();
    timed.sort_unstable_by(|left, right| {
        (left.0.cmp(&right.0)).then_with(|| ties(world, left.1, right.1))
    });
    for (to, (_, index)) in list.iter_mut().zip(timed) {
        *to = index;
    }
}
