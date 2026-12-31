//! A cancelled workflow can outlive its connection to the computer doing the work.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::task::AbortHandle;
use vanish_db::rusqlite::{Connection, Transaction};

use super::agents::start_key;
use super::store::{self, State, Step};
use super::{Error, Workflows};
use crate::host::{AgentLaunch, AgentTurn};

#[derive(Serialize, Deserialize)]
pub(super) struct Stop {
    launch: AgentLaunch,
    turn: Option<AgentTurn>,
}

impl Stop {
    fn save(&self, tx: &Transaction<'_>) -> Result<(), Error> {
        tx.prepare_cached(
            "INSERT OR REPLACE INTO workflow_agent_stops (key, record) VALUES (?1, ?2)",
        )?
        .execute((&self.launch.key, store::encode(self)?))?;
        Ok(())
    }
}

/// Written in the same commit that cancels the run. A start can reach the peer after its stop,
/// so a missing turn alone is not an acknowledgement.
pub(super) fn request(
    tx: &Transaction<'_>,
    run_id: &str,
    step: &Step,
) -> Result<Option<Stop>, Error> {
    let State::Agent {
        round,
        correction,
        launch,
        turn,
        ..
    } = &step.state
    else {
        return Ok(None);
    };
    let launch = match (launch, turn) {
        (Some(launch), _) => launch.clone(),
        (_, Some(turn)) => AgentLaunch {
            key: start_key(run_id, &step.name, *round, *correction),
            environment: turn.environment_id.clone(),
            thread_id: None,
        },
        // A resumed step that has not been driven yet.
        (None, None) => return Ok(None),
    };
    let stop = Stop {
        launch,
        turn: turn.clone(),
    };
    stop.save(tx)?;
    Ok(Some(stop))
}

pub(super) fn pending(c: &Connection) -> Result<Vec<Stop>, Error> {
    store::records(c, "SELECT record FROM workflow_agent_stops", [])
}

pub(super) struct Stopping {
    task: AbortHandle,
    /// A late reply can give us the turn id, including from a peer too old to stop by key.
    starting: Option<AbortHandle>,
}

impl Drop for Stopping {
    fn drop(&mut self) {
        self.task.abort();
        if let Some(starting) = &self.starting {
            starting.abort();
        }
    }
}

impl Workflows {
    pub(super) fn stop_agent(&self, stop: Stop, mut follower: Option<AbortHandle>) {
        let mut memory = self.memory();
        if (memory.closed || stop.turn.is_some())
            && let Some(task) = follower.take()
        {
            task.abort();
        }
        if memory.closed {
            return;
        }
        let key = stop.launch.key.clone();
        let workflows = self.clone();
        let task = tokio::spawn(async move { workflows.deliver_stop(stop).await });
        memory.stopping.insert(
            key,
            Stopping {
                task: task.abort_handle(),
                starting: follower,
            },
        );
    }

    /// Also covers a parallel branch that ended the run before the reply.
    pub(super) async fn launch_answered(
        &self,
        launch: AgentLaunch,
        turn: AgentTurn,
    ) -> Result<(), Error> {
        let stop = Stop {
            launch,
            turn: Some(turn),
        };
        let stop = self
            .write(move |tx| {
                stop.save(tx)?;
                Ok(stop)
            })
            .await?;
        self.stop_agent(stop, None);
        Ok(())
    }

    async fn deliver_stop(&self, stop: Stop) {
        let mut pause = Duration::from_secs(2);
        loop {
            let result = match &stop.turn {
                Some(turn) => self.inner.host.interrupt_agent(turn).await,
                None => self.inner.host.cancel_launch(&stop.launch).await,
            };
            if result.is_ok() {
                let _gate = self.inner.gate.lock().await;
                let key = stop.launch.key.clone();
                let removed = self
                    .write(move |tx| {
                        tx.prepare_cached("DELETE FROM workflow_agent_stops WHERE key = ?1")?
                            .execute([key])?;
                        Ok(())
                    })
                    .await;
                match removed {
                    Ok(()) => {
                        self.memory().stopping.remove(&stop.launch.key);
                        return;
                    }
                    Err(error) => tracing::warn!(%error, "could not record the agent stop"),
                }
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(Duration::from_secs(300));
        }
    }
}
