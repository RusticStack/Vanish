//! File calls that can hang (a dead share, a failing disk) run on a thread of their
//! own: the caller gets an answer or a timeout, and other requests keep going.

use std::io;
use std::sync::mpsc;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);
/// Calls one volume may have under way. A hung volume holds these and no more.
const PER_VOLUME: usize = 8;
const IN_ALL: usize = 64;

static BUSY: Mutex<Vec<Slot>> = Mutex::new(Vec::new());
static FREED: Condvar = Condvar::new();

thread_local! {
    /// Set on a thread that runs a call: what it calls in turn holds the lane already.
    static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The drive or share of a path; on Linux its first two folders, where mounts are.
pub(crate) fn volume(path: &str) -> String {
    let parts = path.split(['/', '\\']).filter(|part| !part.is_empty());
    let count = if path.starts_with(r"\\") || path.starts_with("//") {
        2
    } else if path.as_bytes().get(1) == Some(&b':') {
        1
    } else {
        2
    };
    parts
        .take(count)
        .collect::<Vec<_>>()
        .join("/")
        .to_lowercase()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Other,
    Read,
    Write,
}

#[derive(Clone, PartialEq, Eq)]
struct Slot {
    volume: String,
    file: Option<String>,
    access: Access,
}

struct Lane(Slot);

impl Drop for Lane {
    fn drop(&mut self) {
        let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = busy.iter().position(|held| *held == self.0) {
            busy.swap_remove(at);
        }
        FREED.notify_all();
    }
}

fn hung(path: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        format!("Timed out waiting for the file system at '{path}'."),
    )
}

fn lane(path: &str, access: Access, deadline: Instant) -> io::Result<Lane> {
    // Reserve the requested name before starting the worker. A read after a timeout
    // must wait even if the writer has not yet reached the lock on the real path.
    let slot = Slot {
        volume: volume(path),
        file: (access != Access::Other).then(|| {
            if cfg!(windows) {
                path.to_lowercase()
            } else {
                path.to_owned()
            }
        }),
        access,
    };
    let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
    while busy.len() >= IN_ALL
        || busy
            .iter()
            .filter(|held| held.volume == slot.volume)
            .count()
            >= PER_VOLUME
        || (access != Access::Other
            && busy.iter().any(|held| {
                (access == Access::Write || held.access == Access::Write) && held.file == slot.file
            }))
    {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(hung(path));
        }
        busy = FREED
            .wait_timeout(busy, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    busy.push(slot.clone());
    Ok(Lane(slot))
}

/// Runs `call`, which touches the volume of `path`. A call given up on keeps its lane
/// until the operating system returns it.
pub(crate) fn run<T: Send + 'static>(
    path: &str,
    call: impl FnOnce() -> T + Send + 'static,
) -> io::Result<T> {
    run_within(path, Access::Other, TIMEOUT, call)
}

pub(crate) fn run_within<T: Send + 'static>(
    path: &str,
    access: Access,
    timeout: Duration,
    call: impl FnOnce() -> T + Send + 'static,
) -> io::Result<T> {
    if INSIDE.get() {
        return Ok(call());
    }
    let deadline = Instant::now() + timeout;
    let lane = lane(path, access, deadline)?;
    let (answer, answered) = mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        INSIDE.set(true);
        let out = call();
        drop(lane);
        let _ = answer.send(out);
    })?;
    answered
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| hung(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_or_retry_waits_for_a_write_that_outlived_its_answer() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("late write.txt");
        std::fs::write(&path, "original").unwrap();
        let name = path.to_str().unwrap();
        let (release, held) = mpsc::channel::<()>();
        let target = path.clone();
        let write = run_within(name, Access::Write, Duration::ZERO, move || {
            held.recv().unwrap();
            std::fs::write(target, "late").unwrap();
        });
        assert_eq!(write.unwrap_err().kind(), io::ErrorKind::TimedOut);
        for access in [Access::Read, Access::Write] {
            let waiting = lane(name, access, Instant::now());
            assert!(waiting.is_err_and(|error| error.kind() == io::ErrorKind::TimedOut));
            #[cfg(windows)]
            assert!(lane(&name.to_uppercase(), access, Instant::now()).is_err());
        }
        release.send(()).unwrap();
        let target = path.clone();
        let read = run_within(name, Access::Read, TIMEOUT, move || {
            std::fs::read_to_string(target)
        });
        assert_eq!(read.unwrap().unwrap(), "late");
    }

    #[test]
    fn a_hung_volume_keeps_its_lanes_and_leaves_the_others_free() {
        let wait = Duration::from_millis(50);
        let (release, held) = mpsc::channel::<()>();
        let held = std::sync::Arc::new(Mutex::new(held));
        for _ in 0..PER_VOLUME {
            let held = std::sync::Arc::clone(&held);
            let stuck = run_within(r"\\dead\share\a", Access::Other, wait, move || {
                let _ = held.lock().map(|held| held.recv());
            });
            assert_eq!(stuck.map_err(|e| e.kind()), Err(io::ErrorKind::TimedOut));
        }
        let mut ran = false;
        let refused = run_within(r"\\dead\share\b", Access::Other, wait, || ());
        assert_eq!(refused.map_err(|e| e.kind()), Err(io::ErrorKind::TimedOut));
        if run_within("/elsewhere/entirely", Access::Other, wait, || true).unwrap_or(false) {
            ran = true;
        }
        assert!(ran);
        drop(release);
        assert!(run_within(r"\\dead\share\c", Access::Other, TIMEOUT, || ()).is_ok());
    }
}
