//! A later disconnect, stop or removal takes precedence over a server update.
use crate::MachineError;
use std::collections::HashMap;
use tokio::sync::oneshot;

/// A connection is deliberately closed partway through an update, so the cancellation
/// handle has to outlive that connection.
#[derive(Default)]
pub(super) struct Updates(HashMap<String, oneshot::Sender<()>>);

pub(super) struct Update(oneshot::Receiver<()>);

impl Updates {
    pub fn start(&mut self, id: &str) -> Result<Update, MachineError> {
        if self.0.contains_key(id) {
            return Err(MachineError::Cancelled);
        }
        let (cancel, watch) = oneshot::channel();
        self.0.insert(id.to_owned(), cancel);
        Ok(Update(watch))
    }

    pub fn cancel(&mut self, id: &str) {
        self.0.remove(id);
    }
}

impl Update {
    pub async fn prepare<T>(&mut self, work: impl Future<Output = T>) -> Result<T, MachineError> {
        tokio::select! {
            biased;
            _ = &mut self.0 => Err(MachineError::Cancelled),
            result = work => Ok(result),
        }
    }

    pub fn current(&mut self) -> bool {
        matches!(self.0.try_recv(), Err(oneshot::error::TryRecvError::Empty))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn turning_a_host_off_during_preparation_prevents_the_stop() -> Result<(), MachineError> {
        let mut updates = Updates::default();
        let mut first = updates.start("server")?;
        let mut other = updates.start("build")?;
        assert!(updates.start("server").is_err());
        let interrupted = first
            .prepare(async {
                updates.cancel("server");
                std::future::pending::<()>().await;
            })
            .await;
        assert!(matches!(interrupted, Err(MachineError::Cancelled)));
        assert!(other.current());
        Ok(())
    }

    #[tokio::test]
    async fn removal_during_stop_prevents_reopening_even_if_the_id_is_reused()
    -> Result<(), MachineError> {
        let mut updates = Updates::default();
        let mut old = updates.start("server")?;
        old.prepare(std::future::ready(())).await?;
        assert!(old.current());
        updates.cancel("server");
        let mut new = updates.start("server")?;
        assert!(!old.current());
        assert!(new.current());
        Ok(())
    }
}
