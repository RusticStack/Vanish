//! The storage volumes of this computer.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mount {
    pub(super) path: String,
    pub(super) label: Option<String>,
    /// Vanish keeps its data or its worktrees here.
    pub(super) is_ours: bool,
    pub(super) is_wsl_drive: bool,
}

/// `folders` are the real paths of what Vanish stores.
#[cfg(windows)]
pub(super) fn list(folders: &[String]) -> Vec<Mount> {
    let drive = |path: &str| {
        let path = path.strip_prefix(r"\\?\").unwrap_or(path);
        let mut chars = path.chars();
        chars
            .next()
            .filter(|_| chars.next() == Some(':'))
            .map(|letter| letter.to_ascii_uppercase())
    };
    let ours: Vec<char> = folders.iter().filter_map(|folder| drive(folder)).collect();
    crate::sys::fixed_drives()
        .into_iter()
        .map(|(path, label)| Mount {
            is_ours: drive(&path).is_some_and(|letter| ours.contains(&letter)),
            path,
            label,
            is_wsl_drive: false,
        })
        .collect()
}

#[cfg(unix)]
pub(super) fn list(folders: &[String]) -> Vec<Mount> {
    parse(
        &std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default(),
        folders,
    )
}

#[cfg(any(unix, test))]
pub(super) use linux::parse;

#[cfg(any(unix, test))]
mod linux {
    use indexmap::IndexMap;

    use super::Mount;

    const STORAGE: [&str; 19] = [
        "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "jfs", "reiserfs", "vfat", "exfat", "ntfs",
        "ntfs3", "fuseblk", "bcachefs", "apfs", "hfs", "hfsplus", "ufs", "nilfs2",
    ];
    const SYSTEM: [&str; 15] = [
        "/boot",
        "/efi",
        "/recovery",
        "/snap",
        "/dev",
        "/proc",
        "/sys",
        "/run",
        "/etc",
        "/usr",
        "/var/lib/docker",
        "/var/lib/containers",
        "/var/lib/kubelet",
        "/var/lib/snapd",
        "/var/snap",
    ];

    struct Entry {
        path: String,
        root: String,
        kind: String,
        source: String,
        is_read_only: bool,
        is_wsl_drive: bool,
        /// The same for every mount of one volume.
        volume: String,
    }

    /// `\040` stands for a space.
    pub(crate) fn unescape(field: &str) -> String {
        let mut parts = field.split('\\');
        let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
        for part in parts {
            match part
                .get(..3)
                .and_then(|octal| u8::from_str_radix(octal, 8).ok())
            {
                Some(byte) => {
                    bytes.push(byte);
                    bytes.extend(part.bytes().skip(3));
                }
                None => {
                    bytes.push(b'\\');
                    bytes.extend(part.bytes());
                }
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn contains(parent: &str, child: &str) -> bool {
        let rest = child.strip_prefix(parent.trim_end_matches('/'));
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    fn entry(line: &str) -> Option<Entry> {
        let fields: Vec<&str> = line.split(' ').collect();
        let separator = 6 + fields.get(6..)?.iter().position(|field| *field == "-")?;
        let after = |index: usize| fields.get(separator + index).copied().unwrap_or_default();
        let device = *fields.get(2)?;
        let path = unescape(fields.get(4)?);
        if !path.starts_with('/') {
            return None;
        }
        let path = match path.trim_end_matches('/') {
            "" => "/".to_owned(),
            path => path.to_owned(),
        };
        let (kind, source) = (after(1), unescape(after(2)));
        let options: Vec<&str> = after(3).split([',', ';']).collect();
        let is_drive = |option: &&str| {
            let drive = option.strip_prefix("path=").map(str::as_bytes);
            matches!(drive, Some([letter, b':'] | [letter, b':', b'\\']) if letter.is_ascii_alphabetic())
        };
        let volume = if !device.starts_with("0:") || kind == "9p" {
            format!("device {device}")
        } else if source.starts_with("/dev/") {
            format!("source {source}")
        } else {
            format!("mount {path}")
        };
        Some(Entry {
            root: unescape(fields.get(3)?),
            is_read_only: fields.get(5)?.split(',').any(|option| option == "ro"),
            is_wsl_drive: kind == "drvfs"
                || kind == "9p" && options.contains(&"aname=drvfs") && options.iter().any(is_drive),
            kind: kind.to_owned(),
            path,
            source,
            volume,
        })
    }

    fn is_virtual(source: &str) -> bool {
        let name = source.strip_prefix("/dev/").unwrap_or_default();
        ["loop", "zram", "ram", "sr"]
            .iter()
            .any(|kind| name.starts_with(kind))
    }

    /// Reads `/proc/self/mountinfo`. Each volume is listed once, also with bind mounts and btrfs
    /// subvolumes, and a folder of ours below a bind mount marks the volume behind it.
    pub(crate) fn parse(mountinfo: &str, folders: &[String]) -> Vec<Mount> {
        // A later mount hides an earlier one at the same path.
        let mut visible: IndexMap<String, Entry> = IndexMap::new();
        for entry in mountinfo.lines().filter_map(entry) {
            visible.insert(entry.path.clone(), entry);
        }
        let holder = |folder: &String| {
            let holders = visible
                .values()
                .filter(|entry| contains(&entry.path, folder));
            holders
                .max_by_key(|entry| entry.path.len())
                .map(|entry| entry.volume.clone())
        };
        let ours: Vec<String> = folders.iter().filter_map(holder).collect();
        let mut volumes: IndexMap<String, Entry> = IndexMap::new();
        for (_, entry) in visible {
            let is_storage = STORAGE.contains(&entry.kind.as_str()) || entry.is_wsl_drive;
            let is_system = !ours.contains(&entry.volume)
                && !contains("/run/media", &entry.path)
                && SYSTEM.iter().any(|prefix| contains(prefix, &entry.path));
            if !is_storage
                || is_system
                || is_virtual(&entry.source)
                || entry.is_read_only && entry.path != "/"
            {
                continue;
            }
            let key = |entry: &Entry| {
                (
                    entry.path != "/",
                    entry.root != "/",
                    entry.path.len(),
                    entry.path.clone(),
                )
            };
            match volumes.get_mut(&entry.volume) {
                Some(kept) if key(kept) <= key(&entry) => {}
                Some(kept) => *kept = entry,
                None => {
                    volumes.insert(entry.volume.clone(), entry);
                }
            }
        }
        let mount = |(volume, entry): (String, Entry)| Mount {
            path: entry.path,
            label: None,
            is_ours: ours.contains(&volume),
            is_wsl_drive: entry.is_wsl_drive,
        };
        volumes.into_iter().map(mount).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_is_listed_once_and_system_mounts_are_not() {
        let mountinfo = r"
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
23 22 0:21 / /proc rw - proc proc rw
24 22 259:1 / /boot/efi rw - vfat /dev/nvme0n1p1 rw
25 22 7:0 / /snap/core/1 ro - squashfs /dev/loop0 ro
26 22 7:1 / /mnt/image rw - ext4 /dev/loop1 rw
27 22 8:1 /home /home rw - btrfs /dev/sda1 rw
28 22 8:1 / /data rw - btrfs /dev/sda1 rw
29 27 8:17 / /home/me/My\040Disk rw - ext4 /dev/sdb1 rw
30 22 8:33 / /run/media/me/usb rw - exfat /dev/sdc1 rw
31 22 8:49 / /media/cd ro - ext4 /dev/sdd1 ro
32 22 0:50 / /mnt/c rw - 9p C:\134 rw,aname=drvfs;path=C:\;uid=1000
33 22 0:51 / /mnt/share rw - 9p other rw,aname=other
34 22 8:65 /cache /var/lib/docker rw - ext4 /dev/sde1 rw
35 22 8:81 / /etc/vanish rw - ext4 /dev/sdf1 rw
36 27 8:81 /state /home/me/.vanish rw - ext4 /dev/sdf1 rw
";
        let mounts = parse(mountinfo, &["/home/me/.vanish/data".to_owned()]);
        let list: Vec<_> = mounts
            .iter()
            .map(|m| (m.path.as_str(), m.is_ours, m.is_wsl_drive))
            .collect();
        assert_eq!(
            list,
            [
                ("/", false, false),
                ("/data", false, false),
                ("/home/me/My Disk", false, false),
                ("/run/media/me/usb", false, false),
                ("/mnt/c", false, true),
                ("/etc/vanish", true, false),
            ]
        );
    }
}
