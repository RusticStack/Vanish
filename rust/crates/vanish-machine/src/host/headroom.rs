//! Available RAM in the cgroup of a new Linux agent.

use std::fs::read_to_string;
use std::io::ErrorKind;
use std::path::Path;

/// Absolute paths, innermost first, including the root of the visible hierarchy.
pub(super) fn hierarchy(mount: &str, path: &str) -> Option<Vec<String>> {
    if !path.starts_with('/') || path.split('/').any(|part| matches!(part, "." | "..")) {
        return None;
    }
    let mut path = path.trim_end_matches('/');
    let mut groups = vec![format!("{mount}{path}")];
    while let Some((parent, _)) = path.rsplit_once('/') {
        path = parent;
        groups.push(format!("{mount}{path}"));
    }
    Some(groups)
}

pub(super) fn capacity(
    mut total: u64,
    mut available: u64,
    groups: &[String],
) -> Option<(u64, u64)> {
    if total == 0 || available > total {
        return None;
    }
    for group in groups {
        let path = Path::new(group);
        let max = match read_to_string(path.join("memory.max")) {
            Ok(max) if max.trim() == "max" => continue,
            Ok(max) => max.trim().parse::<u64>().ok()?,
            // The root, a disabled controller and a not-yet-created slice have no counters.
            Err(e)
                if e.kind() == ErrorKind::NotFound
                    && !path.join("memory.current").try_exists().ok()? =>
            {
                continue;
            }
            Err(_) => return None,
        };
        let current = read_to_string(path.join("memory.current"))
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()?;
        let cache = read_to_string(path.join("memory.stat"))
            .ok()
            .and_then(|stat| {
                stat.lines().find_map(|line| {
                    line.strip_prefix("inactive_file ")?
                        .trim()
                        .parse::<u64>()
                        .ok()
                })
            })
            .filter(|cache| *cache <= current)
            .unwrap_or(0);
        // Each parent's current already includes the children and their cache. Subtract once
        // at that level. Swap and memory.high do not change the hard RAM limit.
        total = total.min(max);
        available = available.min(max.saturating_sub(current - cache));
    }
    Some((total, available.min(total)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, write};

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn the_agents_ancestors_limit_placement_even_when_the_leaf_is_uncapped() {
        let root = tempfile::tempdir().unwrap();
        let mount = root.path().to_str().unwrap();
        let groups = hierarchy(mount, "/user.slice/agents.slice/ours.slice").unwrap();
        let paths = groups.iter().map(Path::new).collect::<Vec<_>>();
        let [leaf, agents, user, _] = paths[..] else {
            panic!("four levels")
        };
        create_dir_all(agents).unwrap();
        write(agents.join("memory.max"), (8 * GIB).to_string()).unwrap();
        write(agents.join("memory.current"), (15 * GIB / 2).to_string()).unwrap();
        write(agents.join("memory.high"), GIB.to_string()).unwrap();
        write(agents.join("memory.swap.max"), "0").unwrap();
        write(user.join("memory.max"), (16 * GIB).to_string()).unwrap();
        write(user.join("memory.current"), (15 * GIB).to_string()).unwrap();
        let read = || capacity(32 * GIB, 20 * GIB, &groups);
        assert_eq!(read(), Some((8 * GIB, GIB / 2)), "the future slice");
        create_dir_all(leaf).unwrap();
        write(leaf.join("memory.max"), "max").unwrap();
        assert_eq!(read(), Some((8 * GIB, GIB / 2)));

        let cache = format!("inactive_file {}\nactive_file {}\n", GIB, GIB);
        write(agents.join("memory.stat"), &cache).unwrap();
        write(user.join("memory.stat"), &cache).unwrap();
        assert_eq!(
            read(),
            Some((8 * GIB, 3 * GIB / 2)),
            "cache is reclaimed once"
        );
        write(agents.join("memory.max"), "max").unwrap();
        assert_eq!(
            read(),
            Some((16 * GIB, 2 * GIB)),
            "the ancestor still binds"
        );
        write(user.join("memory.max"), "max").unwrap();
        assert_eq!(read(), Some((32 * GIB, 20 * GIB)));
        write(leaf.join("memory.max"), "100").unwrap();
        assert_eq!(read(), None, "a missing current reading is unknown");
        write(leaf.join("memory.current"), "110").unwrap();
        assert_eq!(read(), Some((100, 0)));
        write(leaf.join("memory.max"), "?").unwrap();
        assert_eq!(read(), None);
    }

    #[test]
    fn the_servers_own_leaf_does_not_constrain_a_separate_slice() {
        let root = tempfile::tempdir().unwrap();
        let mount = root.path().to_str().unwrap();
        let leaf = root.path().join("server");
        create_dir_all(&leaf).unwrap();
        write(leaf.join("memory.max"), "80").unwrap();
        write(leaf.join("memory.current"), "75").unwrap();
        let read = |group| capacity(100, 40, &hierarchy(mount, group)?);
        assert_eq!(read("/server"), Some((80, 5)));
        assert_eq!(read("/agents/new"), Some((100, 40)));
        assert_eq!(read("/"), Some((100, 40)));
        assert_eq!(read("/../../other"), None);
    }
}
