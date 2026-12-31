//! The stacks among a chat's pull requests: GitHub's own, and those their branches show.

use std::collections::{HashMap, HashSet};

use crate::{DateTimeUtc, PullRequestState, ThreadPullRequestLink as Link};

/// Repository names are case insensitive. Gitea installation paths are case sensitive.
pub type Key = (String, u64);

#[must_use]
pub fn key(host: &str, repository: &str, number: u64) -> Key {
    let repository = repository.trim();
    let mut name = super::host_key_with_capacity(host, repository.len() + 1);
    name.push('/');
    name.extend(repository.chars().flat_map(char::to_lowercase));
    (name, number)
}

#[must_use]
pub fn key_of(link: &Link) -> Key {
    key(&link.host, &link.repository, link.number)
}

#[derive(Debug)]
pub struct Chain<'a> {
    pub native: bool,
    /// Each with how many lie below it.
    pub layers: Vec<(&'a Link, usize)>,
}

#[must_use]
pub fn is_open(link: &Link) -> bool {
    link.snapshot
        .as_ref()
        .is_none_or(|snapshot| snapshot.state == PullRequestState::Open)
}

/// One that landed on a branch before the pull request from that branch was linked does not lie
/// on top of it.
fn landed_before_linked(link: &Link, parent: &Link) -> bool {
    let Some(snapshot) = link.snapshot.as_ref().filter(|_| !is_open(link)) else {
        return false;
    };
    let at = |at: &Option<Option<String>>| {
        let at = at.as_ref().and_then(Option::as_deref);
        at.and_then(DateTimeUtc::parse)
    };
    let landed = at(&snapshot.merged_at).or_else(|| at(&snapshot.closed_at));
    let linked = DateTimeUtc::parse(&parent.linked_at);
    matches!((landed, linked), (Some(landed), Some(linked)) if landed < linked)
}

fn native<'a>(links: &[&'a Link]) -> Vec<Chain<'a>> {
    let mut stacks: Vec<((String, &str), Vec<&Link>)> = Vec::new();
    for link in links {
        let Some(stack) = &link.stack else { continue };
        let id = (key_of(link).0, stack.id.as_str());
        match stacks.iter_mut().find(|(other, _)| *other == id) {
            Some((_, members)) => members.push(link),
            None => stacks.push((id, vec![link])),
        }
    }
    let chain = |(_, mut members): (_, Vec<&'a Link>)| {
        // A saved snapshot can lag behind newer members of its stack: the fullest one counts,
        // and of equals the first.
        let numbers: HashSet<u64> = members.iter().map(|member| member.number).collect();
        let layers = members
            .iter()
            .filter_map(|member| Some(&member.stack.as_ref()?.layers))
            .rev()
            .max_by_key(|layers| {
                let known = layers
                    .iter()
                    .filter(|layer| numbers.contains(&layer.number));
                (known.count(), layers.len())
            });
        members.sort_by_key(|member| {
            layers
                .and_then(|layers| layers.iter().rposition(|one| one.number == member.number))
                .unwrap_or(usize::MAX)
        });
        Chain {
            native: true,
            layers: members
                .into_iter()
                .enumerate()
                .map(|(depth, link)| (link, depth))
                .collect(),
        }
    };
    stacks.into_iter().map(chain).collect()
}

/// The chains of the links that are shown.
#[must_use]
pub fn chains<'a>(links: &[&'a Link]) -> Vec<Chain<'a>> {
    let mut chains = native(links);
    let mut placed: HashSet<Key> = chains
        .iter()
        .flat_map(|chain| &chain.layers)
        .map(|(link, _)| key_of(link))
        .collect();
    let remaining: Vec<(&Link, Key)> = links
        .iter()
        .map(|link| (*link, key_of(link)))
        .filter(|(_, key)| !placed.contains(key))
        .collect();
    let mut heads: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (at, (link, key)) in remaining.iter().enumerate() {
        if let Some(snapshot) = &link.snapshot {
            let branch = (key.0.as_str(), snapshot.head_branch.as_str());
            heads.entry(branch).or_default().push(at);
        }
    }
    let parent_of = |at: usize| {
        let (link, key) = &remaining[at];
        let base = link.snapshot.as_ref()?.base_branch.as_str();
        let candidates = heads.get(&(key.0.as_str(), base))?;
        // A reopened branch keeps its closed and merged ones; its single open one is the parent.
        let mut open = candidates.iter().filter(|at| is_open(remaining[**at].0));
        let parent = match candidates.as_slice() {
            [only] => *only,
            _ => *open.next().filter(|_| open.next().is_none())?,
        };
        (parent != at && !landed_before_linked(link, remaining[parent].0)).then_some(parent)
    };
    let parents: Vec<Option<usize>> = (0..remaining.len()).map(parent_of).collect();
    let mut children: HashMap<&Key, Vec<usize>> = HashMap::new();
    for (at, parent) in parents.iter().enumerate() {
        if let Some(parent) = parent {
            children.entry(&remaining[*parent].1).or_default().push(at);
        }
    }
    for base in (0..remaining.len()).filter(|at| parents[*at].is_none()) {
        let mut layers = Vec::new();
        let mut pending = vec![(base, 0)];
        while let Some((at, depth)) = pending.pop() {
            let (link, key) = &remaining[at];
            // Two links can name the same pull request; its children count once.
            if !placed.insert(key.clone()) {
                continue;
            }
            layers.push((*link, depth));
            let above = children.get(key).map_or(&[][..], Vec::as_slice);
            pending.extend(above.iter().rev().map(|child| (*child, depth + 1)));
        }
        if !layers.is_empty() {
            chains.push(Chain {
                native: false,
                layers,
            });
        }
    }
    // Links in a circle have no base; each stands alone.
    for (link, key) in &remaining {
        if placed.insert(key.clone()) {
            chains.push(Chain {
                native: false,
                layers: vec![(*link, 0)],
            });
        }
    }
    chains
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn link(number: u64, head: &str, base: &str, state: &str) -> serde_json::Result<Link> {
        serde_json::from_value(json!({
            "host": "https://git.example/Code", "repository": "a/b", "number": number,
            "url": format!("https://git.example/Code/a/b/pulls/{number}"),
            "source": "agent", "linkedAt": "2026-01-02T00:00:00Z",
            "snapshot": {
                "state": state, "title": head, "headBranch": head, "baseBranch": base,
                "isDraft": false, "updatedAt": null, "syncedAt": "2026-01-04T00:00:00Z",
            },
            "stack": null,
        }))
    }

    fn layers(chains: &[Chain<'_>]) -> Vec<Vec<(u64, usize)>> {
        chains
            .iter()
            .map(|chain| {
                chain
                    .layers
                    .iter()
                    .map(|(link, depth)| (link.number, *depth))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn only_the_reopened_parent_on_this_instance_counts() -> serde_json::Result<()> {
        let old = link(1, "base", "main", "closed")?;
        let base = link(2, "base", "main", "open")?;
        let mut child = link(3, "feature", "base", "open")?;
        child.host.push('/');
        let mut other = link(4, "feature", "base", "open")?;
        other.host = "https://git.example/code".into();
        let mut earlier = link(5, "old", "base", "merged")?;
        if let Some(snapshot) = &mut earlier.snapshot {
            snapshot.merged_at = Some(Some("2026-01-01T00:00:00Z".into()));
        }
        let graph = chains(&[&old, &base, &child, &child, &other, &earlier]);
        assert_eq!(
            layers(&graph),
            [
                vec![(1, 0)],
                vec![(2, 0), (3, 1)],
                vec![(4, 0)],
                vec![(5, 0)]
            ]
        );
        Ok(())
    }

    #[test]
    fn native_stack_ties_keep_the_first_order_and_cycles_stand_alone() -> serde_json::Result<()> {
        let mut first = link(1, "one", "main", "open")?;
        let mut second = link(2, "two", "main", "open")?;
        let a = link(3, "a", "b", "open")?;
        let b = link(4, "b", "a", "open")?;
        let stack = |order: [u64; 2]| {
            serde_json::from_value(json!({
                "kind": "native", "number": 1, "id": "stack", "base": "main", "url": first.url,
                "layers": order.map(|number| json!({"number": number, "headBranch": "branch", "state": "open"}))
            }))
        };
        first.stack = Some(stack([2, 1])?);
        second.stack = Some(stack([1, 2])?);
        let graph = chains(&[&first, &second, &a, &b]);
        assert_eq!(
            layers(&graph),
            [vec![(2, 0), (1, 1)], vec![(3, 0)], vec![(4, 0)]]
        );
        assert_eq!(
            graph.iter().map(|chain| chain.native).collect::<Vec<_>>(),
            [true, false, false]
        );
        Ok(())
    }
}
