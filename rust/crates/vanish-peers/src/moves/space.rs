//! Space promised to incoming transfers. The database writer never waits for a volume.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use super::MOVE_RESERVE;
use crate::Host;

const UNKNOWN: &str =
    "The destination could not check free disk space. Check its storage and retry.";
const FULL: &str =
    "The destination needs more free disk space for this move. Free space and retry.";

pub(super) fn space_for(free: Option<u64>, required: u64) -> Result<(), &'static str> {
    if free.ok_or(UNKNOWN)?.saturating_sub(required) < MOVE_RESERVE {
        return Err(FULL);
    }
    Ok(())
}

#[derive(Clone, Default)]
pub(super) struct Space(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    volumes: HashMap<u64, Volume>,
    revision: u64,
}

struct Volume {
    available: u64,
    outstanding: u64,
    writers: usize,
}

pub(super) struct Reservation {
    space: Space,
    volume: u64,
    bytes: u64,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut state = self.space.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(volume) = state.volumes.get_mut(&self.volume) {
            volume.writers -= 1;
            volume.outstanding -= self.bytes;
            if volume.writers == 0 {
                state.volumes.remove(&self.volume);
            }
            state.revision = state.revision.wrapping_add(1);
        }
    }
}

impl Space {
    pub(super) async fn reserve(
        &self,
        host: &dyn Host,
        folder: PathBuf,
        bytes: u64,
    ) -> Result<Reservation, &'static str> {
        self.claim(|| host.volume_at(folder.clone()), bytes).await
    }

    async fn claim<F: Future<Output = Option<(u64, u64)>>>(
        &self,
        measure: impl Fn() -> F,
        bytes: u64,
    ) -> Result<Reservation, &'static str> {
        loop {
            let revision = self
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .revision;
            let (key, free) = measure().await.ok_or(UNKNOWN)?;
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            // A writer may have finished during a shared probe. Its bytes may no longer
            // be reserved and not yet be reflected in the answer.
            if state.revision != revision {
                continue;
            }
            // A later reading already includes any bytes written so far. The previous
            // budget accounts for those once. A failed transfer can also give space back.
            let available = state.volumes.get(&key).map_or(free, |v| {
                v.available
                    .min(free)
                    .max(free.saturating_sub(v.outstanding))
            });
            space_for(Some(available), bytes)?;
            let volume = state.volumes.entry(key).or_insert(Volume {
                available,
                outstanding: 0,
                writers: 0,
            });
            volume.outstanding = volume.outstanding.checked_add(bytes).ok_or(FULL)?;
            volume.writers += 1;
            volume.available = available - bytes;
            return Ok(Reservation {
                space: self.clone(),
                volume: key,
                bytes,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_unpromised_space_can_go_to_another_upload() -> Result<(), &'static str> {
        let space = Space::default();
        let first = || async { Some((1, MOVE_RESERVE + 150)) };
        let second = || async { Some((2, MOVE_RESERVE + 150)) };
        let measured = tokio::sync::Notify::new();
        let waiting = || async {
            measured.notified().await;
            first().await
        };
        let measuring = || async {
            measured.notify_one();
            first().await
        };
        let (two, one) =
            tokio::join!(biased; space.claim(waiting, 100), space.claim(measuring, 100));
        let one = one?;
        assert!(matches!(two, Err(FULL)));
        let other = space.claim(second, 150).await?;
        let partly_written = || async { Some((1, MOVE_RESERVE + 60)) };
        let remaining = space.claim(partly_written, 50).await?;
        assert!(matches!(space.claim(first, 1).await, Err(FULL)));
        drop(one);
        let retry = space.claim(first, 100).await?;
        drop((retry, remaining, other));
        let _retry = space.claim(first, 150).await?;
        assert!(matches!(
            space.claim(|| async { None }, 0).await,
            Err(UNKNOWN)
        ));
        Ok(())
    }

    #[tokio::test]
    async fn a_probe_that_overlaps_a_commit_is_repeated() -> Result<(), &'static str> {
        let space = Space::default();
        let free = MOVE_RESERVE + 100;
        let first = space.claim(|| async { Some((1, free)) }, 100).await?;
        let pending = std::cell::Cell::new(Some(first));
        let measure = || {
            let old = pending.take().is_some();
            async move { Some((1, if old { free } else { MOVE_RESERVE })) }
        };
        assert!(matches!(space.claim(measure, 100).await, Err(FULL)));
        Ok(())
    }
}
