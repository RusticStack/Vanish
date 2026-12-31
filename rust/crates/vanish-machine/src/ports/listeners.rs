//! One fresh TCP listener table per scan. Linux resolves only the candidate owners.

use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Listener {
    pub(super) port: u16,
    pub(super) pid: Option<u32>,
}

pub(super) struct Snapshot {
    pub(super) listeners: Vec<Listener>,
    #[cfg(any(unix, test))]
    pub(super) unreadable: HashSet<u32>,
}

#[cfg(windows)]
pub(super) fn snapshot(_pids: &HashSet<u32>) -> Option<Snapshot> {
    let is_local = |address: std::net::IpAddr| address.is_unspecified() || address.is_loopback();
    let all = crate::sys::tcp_listeners()
        .inspect_err(|error| tracing::debug!(%error, "cannot read the listening ports"))
        .ok()?;
    let local = all
        .iter()
        .filter(|listener| is_local(listener.address) && listener.port > 0);
    Some(Snapshot {
        listeners: local
            .map(|listener| Listener {
                port: listener.port,
                pid: (listener.pid > 0).then_some(listener.pid),
            })
            .collect(),
        #[cfg(test)]
        unreadable: HashSet::new(),
    })
}

#[cfg(unix)]
pub(super) fn snapshot(pids: &HashSet<u32>) -> Option<Snapshot> {
    use std::io::ErrorKind;
    let mut sockets = Vec::new();
    for file in ["/proc/net/tcp", "/proc/net/tcp6"] {
        match std::fs::read_to_string(file) {
            Ok(text) => sockets.extend(linux::parse_table(&text)?),
            Err(error) if file.ends_with('6') && error.kind() == ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(linux::owners(sockets, pids, linux::sockets))
}

#[cfg(any(unix, test))]
mod linux {
    use super::{Listener, Snapshot};
    use std::collections::{HashMap, HashSet};
    use std::io;
    use std::net::{Ipv4Addr, Ipv6Addr};

    /// Each 32-bit word of an address is written in the byte order of the machine.
    fn is_local(hex: &str) -> bool {
        let word = |index: usize| {
            let word = hex.get(index * 8..index * 8 + 8)?;
            u32::from_str_radix(word, 16).ok().map(u32::to_le_bytes)
        };
        match hex.len() {
            8 => word(0).is_some_and(|bytes| {
                let address = Ipv4Addr::from(bytes);
                address.is_unspecified() || address == Ipv4Addr::LOCALHOST
            }),
            32 => {
                let mut bytes = [0; 16];
                for (index, part) in bytes.chunks_mut(4).enumerate() {
                    let Some(word) = word(index) else {
                        return false;
                    };
                    part.copy_from_slice(&word);
                }
                let address = Ipv6Addr::from(bytes);
                let mapped = address.to_ipv4_mapped();
                address.is_unspecified()
                    || address.is_loopback()
                    || mapped.is_some_and(|v4| v4.is_unspecified() || v4 == Ipv4Addr::LOCALHOST)
            }
            _ => false,
        }
    }

    pub(super) fn parse_table(table: &str) -> Option<Vec<(u16, u64)>> {
        let mut lines = table.lines();
        if !lines.next()?.contains("local_address") {
            return None;
        }
        let mut listeners = Vec::new();
        for line in lines {
            let mut fields = line.split_whitespace();
            let local = fields.nth(1)?;
            let state = fields.nth(1)?;
            if state != "0A" {
                continue;
            }
            let (address, port) = local.split_once(':')?;
            if !matches!(address.len(), 8 | 32)
                || !address.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return None;
            }
            let port = u16::from_str_radix(port, 16).ok()?;
            let inode = fields.nth(5)?.parse().ok()?;
            if port > 0 && is_local(address) {
                listeners.push((port, inode));
            }
        }
        Some(listeners)
    }

    #[cfg(unix)]
    pub(super) fn sockets(pid: u32) -> io::Result<Vec<u64>> {
        let mut sockets = Vec::new();
        for file in std::fs::read_dir(format!("/proc/{pid}/fd"))? {
            let link = match std::fs::read_link(file?.path()) {
                Ok(link) => link,
                // A descriptor closed during the scan can no longer hold a listener.
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if let Some(inode) = link
                .to_str()
                .and_then(|link| link.strip_prefix("socket:[")?.strip_suffix(']'))
            {
                sockets.push(
                    inode
                        .parse()
                        .map_err(|_| io::Error::other("invalid socket inode"))?,
                );
            }
        }
        Ok(sockets)
    }

    pub(super) fn owners(
        sockets: Vec<(u16, u64)>,
        pids: &HashSet<u32>,
        mut descriptors: impl FnMut(u32) -> io::Result<Vec<u64>>,
    ) -> Snapshot {
        let mut unreadable = HashSet::new();
        let mut owners: HashMap<u64, Vec<u32>> = HashMap::new();
        if !sockets.is_empty() {
            for &pid in pids {
                match descriptors(pid) {
                    Ok(open) => {
                        for inode in open {
                            owners.entry(inode).or_default().push(pid);
                        }
                    }
                    Err(_) => {
                        unreadable.insert(pid);
                    }
                }
            }
        }
        let mut listeners = Vec::new();
        for (port, inode) in sockets {
            if let Some(open) = owners.get(&inode) {
                listeners.extend(open.iter().map(|&pid| Listener {
                    port,
                    pid: Some(pid),
                }));
            } else {
                listeners.push(Listener { port, pid: None });
            }
        }
        Snapshot {
            listeners,
            unreadable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_listeners_of_the_table_count() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 101 1
   1: 00000000:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 102 1
   2: 0201A8C0:0050 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 103 1
   3: 0100007F:0BB9 0100007F:C000 01 00000000:00000000 00:00000000 00000000  1000        0 104 1
   4: 00000000000000000000000001000000:0BBA 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 105 1
   5: 0000000000000000FFFF00000100007F:0BBB 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 106 1
   6: 000080FE00000000FF005452A2A2A2A2:0BBC 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 107 1
";
        assert_eq!(
            linux::parse_table(table).unwrap(),
            [(3000, 101), (8080, 102), (3002, 105), (3003, 106)]
        );
    }

    #[test]
    fn only_a_relevant_unreadable_owner_can_hide_a_listener() {
        let sockets = vec![(3000, 101), (83, 555)];
        let candidates = HashSet::from([23, 24]);
        for unrelated in [0, 1000] {
            let mut visits = 0;
            let inaccessible = 100..100 + unrelated;
            let mut all = sockets.clone();
            all.extend(inaccessible.clone().map(|pid| (4000, u64::from(pid))));
            let snapshot = linux::owners(all, &candidates, |pid| {
                assert!(!inaccessible.contains(&pid));
                visits += 1;
                if pid == 23 {
                    Err(std::io::ErrorKind::PermissionDenied.into())
                } else {
                    Ok(Vec::new())
                }
            });
            assert_eq!(visits, 2);
            assert_eq!(snapshot.unreadable, HashSet::from([23]));
            let known = linux::owners(sockets.clone(), &candidates, |pid| {
                Ok(if pid == 23 { vec![101] } else { Vec::new() })
            });
            assert!(known.unreadable.is_empty());
            assert_eq!(known.listeners[0].pid, Some(23));
            assert_eq!(known.listeners[1].pid, None);
        }
        assert!(linux::parse_table("  sl local_address\n0: bad socket 0A garbage").is_none());
    }

    #[test]
    fn a_socket_of_this_process_is_found() {
        let v4 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let v6 = std::net::TcpListener::bind("[::1]:0").ok();
        let listeners = snapshot(&HashSet::from([std::process::id()]))
            .unwrap()
            .listeners;
        for socket in [Some(v4), v6].into_iter().flatten() {
            let expected = Listener {
                port: socket.local_addr().unwrap().port(),
                pid: Some(std::process::id()),
            };
            assert!(listeners.contains(&expected), "{expected:?}");
        }
    }
}
