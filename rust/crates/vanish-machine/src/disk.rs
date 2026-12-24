//! What the storage screen and the clean-ups ask the file system.

use std::collections::HashSet;
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskSpace {
    /// What this user may still write.
    pub free_bytes: u64,
    pub total_bytes: u64,
}

/// The space on the volume of `path`. Blocks, and for a lost network drive for a long time.
///
/// # Errors
/// The path does not exist or its volume cannot be read.
pub fn disk_space(path: &Path) -> io::Result<DiskSpace> {
    #[cfg(windows)]
    let (free, total) = crate::sys::disk_space(path)?;
    #[cfg(unix)]
    let (free, total) = {
        let stats = rustix::fs::statvfs(path)?;
        let bytes = |blocks: u64| blocks.saturating_mul(stats.f_frsize);
        (bytes(stats.f_bavail), bytes(stats.f_blocks))
    };
    Ok(DiskSpace {
        free_bytes: free.min(total),
        total_bytes: total,
    })
}

/// What deleting this file frees: nothing while another hard link keeps it, else the space it
/// takes on disk.
#[must_use]
pub fn reclaimable_bytes(metadata: &Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() == 1 {
            metadata.blocks().saturating_mul(512)
        } else {
            0
        }
    }
    // The link count needs an open handle here; pnpm stores and the like are counted in full.
    #[cfg(windows)]
    {
        metadata.len()
    }
}

/// Turns off copy-on-write for new files in a folder on btrfs, where a database would otherwise
/// fragment. Does nothing elsewhere. Blocking.
#[cfg(target_os = "linux")]
pub fn disable_copy_on_write(folder: &Path) -> io::Result<()> {
    use rustix::fs::{IFlags, Mode, OFlags};
    const BTRFS: i64 = 0x9123_683e;
    if rustix::fs::statfs(folder)?.f_type as i64 != BTRFS {
        return Ok(());
    }
    let folder = rustix::fs::open(folder, OFlags::RDONLY | OFlags::DIRECTORY, Mode::empty())?;
    let flags = rustix::fs::ioctl_getflags(&folder)?;
    rustix::fs::ioctl_setflags(&folder, flags | IFlags::NOCOW)?;
    Ok(())
}

/// Questions to volumes that may never answer. Each runs on a thread of its own, and a path that
/// still hangs is not asked again.
#[derive(Clone, Default)]
pub(crate) struct SlowPaths(Arc<Mutex<HashSet<PathBuf>>>);

impl SlowPaths {
    pub(crate) async fn ask<T: Send + 'static>(
        &self,
        path: &Path,
        limit: Duration,
        question: impl FnOnce(&Path) -> T + Send + 'static,
    ) -> Option<T> {
        let path = path.to_owned();
        if !self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.clone())
        {
            return None;
        }
        let (done, answer) = tokio::sync::oneshot::channel();
        let (asked, again) = (self.0.clone(), path.clone());
        let thread = std::thread::Builder::new()
            .name("vanish-disk".to_owned())
            .spawn(move || {
                let result = question(&path);
                asked
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&path);
                let _ = done.send(result);
            });
        if thread.is_err() {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&again);
        }
        tokio::time::timeout(limit, answer).await.ok()?.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_hanging_volume_is_asked_once() {
        let slow = SlowPaths::default();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let limit = Duration::from_millis(50);
        let path = Path::new("/lost");
        assert_eq!(
            slow.ask(path, limit, move |_| held.recv().is_ok()).await,
            None
        );
        assert_eq!(
            slow.ask(path, limit, |_| panic!("asked twice")).await,
            None::<bool>
        );
        assert_eq!(
            slow.ask(Path::new("/other"), Duration::from_secs(5), |_| 1)
                .await,
            Some(1)
        );
        release.send(()).unwrap();
        while slow.0.lock().unwrap().contains(path) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(slow.ask(path, Duration::from_secs(5), |_| 2).await, Some(2));
        assert!(disk_space(&std::env::temp_dir()).unwrap().total_bytes > 0);
    }
}
