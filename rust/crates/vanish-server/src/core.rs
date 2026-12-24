//! The core of the server: sessions, commands and effects over the one store.

use std::sync::{Arc, Weak};

use vanish_contracts::ThreadId;
use vanish_core::Env;
use vanish_core::decide::policy::{LiveRuntimePolicy, PolicyHost};
use vanish_core::dispatch::{Completions, Dispatcher};
use vanish_core::effects::launches::Accounts;
use vanish_core::effects::{Effects, Host, Launches};
use vanish_core::ids::RandomIds;
use vanish_core::model::{BoxFuture, Error};
use vanish_core::pulls::PullRequests;
use vanish_core::react::Reactors;
use vanish_core::recovery;
use vanish_core::sessions::Sessions;
use vanish_core::streams::{CoreStreams, Live};
use vanish_db::rusqlite::Connection;
use vanish_git::checkpoint::Checkpoints;
use vanish_github::GitHub;
use vanish_github::source::SourceControl;

use crate::disk::Disk;
use crate::host::records::{Clock, Records};
use crate::repositories::Repositories;

/// Wakes a parent with its finished tasks.
struct Offers(Arc<Reactors>);

impl Completions for Offers {
    fn offer<'a>(&'a self, parent_thread_id: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.offer_delegated_completions(parent_thread_id))
    }
}

pub(crate) struct Core {
    pub(crate) env: Env,
    pub(crate) sessions: Arc<Sessions>,
    pub(crate) dispatcher: Arc<Dispatcher>,
    pub(crate) streams: Arc<CoreStreams>,
    pub(crate) reactors: Arc<Reactors>,
    pub(crate) pulls: PullRequests,
    /// Which account may start its next turn, and when.
    launches: Arc<Launches>,
    /// The dispatcher only borrows it.
    _offers: Arc<Offers>,
}

impl Core {
    pub(crate) fn new(
        records: &Records,
        disk: &Disk,
        repositories: Arc<Repositories>,
        github: GitHub,
        control: SourceControl,
        accounts: Arc<dyn Accounts>,
    ) -> Self {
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
        let launches = Launches::new(accounts, Arc::clone(&env.clock));
        sessions.use_launches(Arc::clone(&launches));
        sessions.use_viewers({
            let live = Arc::clone(&live);
            Arc::new(move |thread_id| live.viewers(thread_id) > 0)
        });
        let dispatcher = Arc::new(Dispatcher::new(env.clone(), Arc::clone(&sessions)));
        let reactors = Arc::new(Reactors::new(
            env.clone(),
            Arc::clone(&sessions),
            Arc::clone(&dispatcher),
        ));
        let offers = Arc::new(Offers(Arc::clone(&reactors)));
        let borrowed: Weak<dyn Completions> = Arc::downgrade(&(Arc::clone(&offers) as _));
        dispatcher.use_completions(borrowed);
        let commands = Arc::clone(&dispatcher) as _;
        let pulls = PullRequests::new(env.clone(), commands, github, control);
        let opened = {
            let sessions = Arc::clone(&sessions);
            move |thread_id: &ThreadId| sessions.viewed(thread_id)
        };
        Self {
            dispatcher,
            reactors,
            pulls,
            launches,
            _offers: offers,
            streams: Arc::new(
                CoreStreams::new(env.clone(), live)
                    .with_opened(opened)
                    .with_repository_identities(move |folder| repositories.known(folder)),
            ),
            sessions,
            env,
        }
    }

    pub(crate) fn effects(
        &self,
        disk: &Disk,
        host: Arc<dyn Host>,
        policy: Arc<dyn PolicyHost>,
    ) -> Effects {
        self.dispatcher.use_policy_host(Arc::clone(&policy));
        let settings = Arc::clone(&self.env.settings);
        Effects::new(
            self.env.clone(),
            Arc::clone(&self.sessions),
            Arc::clone(&self.dispatcher) as _,
            host,
            Arc::new(LiveRuntimePolicy::new(settings).with_host(policy)),
            Checkpoints::new(disk.git.clone()),
            disk.git.clone(),
            Arc::clone(&self.launches),
        )
    }

    /// Before the first turn, or a task that waits for its account runs into the limit again.
    pub(crate) async fn remember_limits(&self) -> Result<(), Error> {
        let now = self.env.clock.now();
        let read = move |conn: &Connection| recovery::active_usage_limits(conn, now);
        for limit in self.env.store.read(read).await? {
            self.launches.observe_persisted(&limit);
        }
        Ok(())
    }
}
