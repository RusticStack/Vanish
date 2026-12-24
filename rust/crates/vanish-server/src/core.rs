//! The core of the server: sessions, commands and effects over the one store.

use std::sync::Arc;

use vanish_core::Env;
use vanish_core::decide::policy::LiveRuntimePolicy;
use vanish_core::dispatch::Dispatcher;
use vanish_core::effects::{Effects, Host};
use vanish_core::ids::RandomIds;
use vanish_core::sessions::Sessions;
use vanish_core::streams::{CoreStreams, Live};
use vanish_git::checkpoint::Checkpoints;

use crate::disk::Disk;
use crate::host::core::Policy;
use crate::host::records::{Clock, Records};

pub(crate) struct Core {
    pub(crate) env: Env,
    pub(crate) sessions: Arc<Sessions>,
    pub(crate) dispatcher: Arc<Dispatcher>,
    pub(crate) streams: CoreStreams,
}

impl Core {
    pub(crate) fn new(records: &Records, disk: &Disk) -> Self {
        let clock = Arc::new(Clock);
        let env = Env {
            store: records.store.clone(),
            ids: Arc::new(RandomIds::new(Arc::clone(&clock) as _)),
            clock,
            settings: Arc::clone(&records.settings) as _,
        };
        let live = Arc::new(Live::default());
        let sessions = Sessions::new(env.clone(), Arc::clone(&live), Vec::new());
        sessions.use_git(disk.driver.clone());
        Self {
            dispatcher: Arc::new(Dispatcher::new(env.clone(), Arc::clone(&sessions))),
            streams: CoreStreams::new(env.clone(), live),
            sessions,
            env,
        }
    }

    pub(crate) fn effects(&self, disk: &Disk, host: Arc<dyn Host>, policy: Policy) -> Effects {
        let settings = Arc::clone(&self.env.settings);
        Effects::new(
            self.env.clone(),
            Arc::clone(&self.sessions),
            Arc::clone(&self.dispatcher) as _,
            host,
            Arc::new(LiveRuntimePolicy::new(settings).with_host(Arc::new(policy))),
            Checkpoints::new(disk.git.clone()),
            disk.git.clone(),
        )
    }
}
