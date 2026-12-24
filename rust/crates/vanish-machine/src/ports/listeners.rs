//! Who listens on the TCP ports of this computer. Blocking.

/// A listening socket that a browser on this computer reaches. The process is unknown when it
/// belongs to another user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Listener {
    pub(super) port: u16,
    pub(super) pid: Option<u32>,
}

/// What is remembered between two scans.
#[derive(Default)]
pub(super) struct Sockets {
    #[cfg(unix)]
    known: linux::Known,
}

impl Sockets {
    /// `None` when the tables cannot be read in full. Part of them could hide who else has a port.
    #[cfg(windows)]
    pub(super) fn listeners(&mut self) -> Option<Vec<Listener>> {
        let is_local =
            |address: std::net::IpAddr| address.is_unspecified() || address.is_loopback();
        let all = crate::sys::tcp_listeners()
            .inspect_err(|error| tracing::debug!(%error, "cannot read the listening ports"))
            .ok()?;
        let local = all
            .iter()
            .filter(|listener| is_local(listener.address) && listener.port > 0);
        Some(
            local
                .map(|listener| Listener {
                    port: listener.port,
                    pid: (listener.pid > 0).then_some(listener.pid),
                })
                .collect(),
        )
    }

    #[cfg(unix)]
    pub(super) fn listeners(&mut self) -> Option<Vec<Listener>> {
        self.known.listeners()
    }

    /// Forgets who had a socket, for a check that must not trust an earlier scan.
    pub(super) fn clear(&mut self) {
        #[cfg(unix)]
        {
            self.known = linux::Known::default();
        }
    }
}

#[cfg(any(unix, test))]
mod linux {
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

    /// The local listening sockets of `/proc/net/tcp` and `tcp6` as `(port, inode)`.
    pub(super) fn parse_table(table: &str) -> Vec<(u16, u64)> {
        let listener = |line: &str| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (address, port) = fields.get(1)?.split_once(':')?;
            let port = u16::from_str_radix(port, 16)
                .ok()
                .filter(|port| *port > 0)?;
            let inode = fields.get(9)?.parse().ok()?;
            (*fields.get(3)? == "0A" && is_local(address)).then_some((port, inode))
        };
        table.lines().skip(1).filter_map(listener).collect()
    }

    #[cfg(unix)]
    pub(super) use known::Known;

    #[cfg(unix)]
    mod known {
        use std::collections::{HashMap, HashSet};
        use std::io::ErrorKind;

        use super::super::Listener;

        /// A socket whose process stays unknown belongs to another user.
        const ATTEMPTS: u32 = 3;

        #[derive(Default)]
        pub(crate) struct Known {
            owners: HashMap<u64, u32>,
            misses: HashMap<u64, u32>,
        }

        impl Known {
            pub(crate) fn listeners(&mut self) -> Option<Vec<Listener>> {
                let mut sockets = Vec::new();
                for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
                    match std::fs::read_to_string(table) {
                        Ok(text) => sockets.extend(super::parse_table(&text)),
                        // A kernel without IPv6.
                        Err(error) if error.kind() == ErrorKind::NotFound => {}
                        Err(_) => return None,
                    }
                }
                let open: HashSet<u64> = sockets.iter().map(|(_, inode)| *inode).collect();
                self.owners.retain(|inode, _| open.contains(inode));
                self.misses.retain(|inode, _| open.contains(inode));
                let mut unknown: HashSet<u64> = open
                    .into_iter()
                    .filter(|inode| !self.owners.contains_key(inode))
                    .filter(|inode| {
                        self.misses
                            .get(inode)
                            .is_none_or(|misses| *misses < ATTEMPTS)
                    })
                    .collect();
                self.find_owners(&mut unknown);
                for inode in unknown {
                    *self.misses.entry(inode).or_default() += 1;
                }
                let listener = |(port, inode): (u16, u64)| Listener {
                    port,
                    pid: self.owners.get(&inode).copied(),
                };
                Some(sockets.into_iter().map(listener).collect())
            }

            fn find_owners(&mut self, unknown: &mut HashSet<u64>) {
                let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
                for process in processes {
                    if unknown.is_empty() {
                        return;
                    }
                    let name = process.file_name();
                    let Some(pid) = name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
                        continue;
                    };
                    let files = std::fs::read_dir(process.path().join("fd"));
                    for file in files.into_iter().flatten().flatten() {
                        let Ok(link) = std::fs::read_link(file.path()) else {
                            continue;
                        };
                        let inode = link
                            .to_str()
                            .and_then(|link| link.strip_prefix("socket:[")?.strip_suffix(']'))
                            .and_then(|inode| inode.parse::<u64>().ok());
                        if let Some(inode) = inode.filter(|inode| unknown.remove(inode)) {
                            self.owners.insert(inode, pid);
                        }
                    }
                }
            }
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
            linux::parse_table(table),
            [(3000, 101), (8080, 102), (3002, 105), (3003, 106)]
        );
    }

    #[test]
    fn a_socket_of_this_process_is_found() {
        let v4 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let v6 = std::net::TcpListener::bind("[::1]:0").ok();
        let mut sockets = Sockets::default();
        let listeners = sockets.listeners().unwrap();
        for socket in [Some(v4), v6].into_iter().flatten() {
            let expected = Listener {
                port: socket.local_addr().unwrap().port(),
                pid: Some(std::process::id()),
            };
            assert!(listeners.contains(&expected), "{expected:?}");
        }
        sockets.clear();
    }
}
