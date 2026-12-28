//! Worker downloads run on demand. A failed transfer waits for an explicit retry.
use tokio::sync::oneshot;

#[derive(Default)]
pub(super) enum Worker {
    #[default]
    Unknown,
    Looking {
        _cancel: oneshot::Sender<()>,
        sending: bool,
    },
    Checked,
    Failed,
}

impl Worker {
    pub fn begin(&mut self, retry: bool) -> Option<oneshot::Receiver<()>> {
        if !(matches!(self, Self::Unknown) || retry && self.failed()) {
            return None;
        }
        let (cancel, stopped) = oneshot::channel();
        *self = Self::Looking {
            _cancel: cancel,
            sending: false,
        };
        Some(stopped)
    }

    pub fn sending(&self) -> bool {
        matches!(self, Self::Looking { sending: true, .. })
    }

    pub fn sending_now(&mut self) {
        if let Self::Looking { sending, .. } = self {
            *sending = true;
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self, Self::Failed)
    }

    pub fn finish(&mut self, success: bool) {
        *self = if success { Self::Checked } else { Self::Failed };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_download_can_retry_without_reopening_the_tunnel() -> Result<(), &'static str>
    {
        let mut worker = Worker::Unknown;
        let old = worker.begin(false).ok_or("first check")?;
        worker.sending_now();
        assert!(worker.sending());
        assert!(worker.begin(true).is_none());
        worker.finish(false);
        assert!(old.await.is_err());
        assert!(worker.failed());
        assert!(worker.begin(false).is_none());
        let next = worker.begin(true).ok_or("explicit retry")?;
        assert!(!worker.sending());
        worker.finish(true);
        assert!(next.await.is_err());
        assert!(!worker.failed());
        assert!(worker.begin(true).is_none());
        Ok(())
    }

    #[tokio::test]
    async fn replacing_a_connection_releases_an_unfinished_check() -> Result<(), &'static str> {
        let mut worker = Worker::Unknown;
        let old = worker.begin(false).ok_or("first check")?;
        worker = Worker::Unknown;
        assert!(worker.begin(false).is_some());
        assert!(old.await.is_err());
        Ok(())
    }
}
