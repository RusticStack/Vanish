//! The space on volumes, some of which may never answer.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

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

#[derive(Clone, Copy)]
pub(crate) struct Destination {
    pub(crate) free: u64,
    pub(crate) volume: Option<u64>,
}

/// A new worktree or attachment directory may not exist yet.
pub(crate) fn destination(path: &Path) -> Option<Destination> {
    for parent in path.ancestors() {
        let space = match disk_space(parent) {
            Ok(space) if space.total_bytes > 0 => space,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            _ => return None,
        };
        let volume = file_id::get_file_id(parent).ok().map(|id| match id {
            file_id::FileId::Inode { device_id, .. } => device_id,
            file_id::FileId::LowRes {
                volume_serial_number,
                ..
            } => u64::from(volume_serial_number),
            file_id::FileId::HighRes {
                volume_serial_number,
                ..
            } => volume_serial_number,
        });
        return Some(Destination {
            free: space.free_bytes,
            volume,
        });
    }
    None
}

type Pending<T> = HashMap<PathBuf, (Instant, watch::Receiver<Option<T>>)>;

/// One kind of question per map. A lost drive can block its own thread indefinitely.
/// Concurrent readers share the answer and its original deadline, never a previous reading.
pub(crate) struct SlowPaths<T>(Arc<Mutex<Pending<T>>>);

impl<T> Default for SlowPaths<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

struct Probe<T> {
    path: PathBuf,
    pending: Arc<Mutex<Pending<T>>>,
}

impl<T> Drop for Probe<T> {
    fn drop(&mut self) {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.path);
    }
}

impl<T: Send + Sync + Clone + 'static> SlowPaths<T> {
    pub(crate) async fn ask(
        &self,
        path: &Path,
        limit: Duration,
        question: impl FnOnce(&Path) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        let (deadline, mut answer) = {
            let mut pending = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((deadline, answer)) = pending.get(path) {
                if Instant::now() >= *deadline {
                    return None;
                }
                (*deadline, answer.clone())
            } else {
                let (done, answer) = watch::channel(None);
                let deadline = Instant::now() + limit;
                pending.insert(path.to_owned(), (deadline, answer.clone()));
                drop(pending);
                let probe = Probe {
                    path: path.to_owned(),
                    pending: Arc::clone(&self.0),
                };
                std::thread::Builder::new()
                    .name("vanish-disk".to_owned())
                    .spawn(move || {
                        let result = question(&probe.path);
                        drop(probe);
                        let _ = done.send(result);
                    })
                    .ok()?;
                (deadline, answer)
            }
        };
        tokio::time::timeout_at(deadline, answer.changed())
            .await
            .ok()?
            .ok()?;
        answer.borrow().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_callers_share_the_answer_but_later_callers_ask_again() {
        let slow = SlowPaths::default();
        let limit = Duration::from_secs(5);
        let path = Path::new("/lost");
        let (release, held) = std::sync::mpsc::channel::<()>();
        let first = slow.ask(path, limit, move |_| held.recv().ok().map(|()| 42));
        let other = slow.ask(path, limit, |_| panic!("asked twice"));
        let (first, other, ()) =
            tokio::join!(biased; first, other, async { release.send(()).unwrap() });
        assert_eq!((first, other), (Some(42), Some(42)));
        assert_eq!(slow.ask(path, limit, |_| Some(8)).await, Some(8));
    }

    #[tokio::test(start_paused = true)]
    async fn a_hanging_volume_is_asked_once() {
        let slow = SlowPaths::default();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let limit = Duration::from_millis(50);
        let path = Path::new("/lost");
        assert_eq!(slow.ask(path, limit, move |_| held.recv().ok()).await, None);
        let at = Instant::now();
        assert_eq!(slow.ask(path, limit, |_| panic!("asked twice")).await, None);
        assert_eq!(Instant::now(), at);
        release.send(()).unwrap();
    }
}
