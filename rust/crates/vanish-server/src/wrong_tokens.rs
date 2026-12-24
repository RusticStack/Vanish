//! Slows down whoever tries tokens of webhooks.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const WITHIN: Duration = Duration::from_secs(60);
/// Wrong ones within a minute that cost nothing: an old address still in some script.
const FREE: u32 = 5;
/// After those, requests of the address take turns of this length.
const TURN: Duration = Duration::from_secs(1);
const WAITING: usize = 8;

struct Tries {
    since: Instant,
    wrong: u32,
    turns: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
pub(crate) struct WrongTokens(Mutex<HashMap<IpAddr, Tries>>);

impl WrongTokens {
    fn tries(&self) -> std::sync::MutexGuard<'_, HashMap<IpAddr, Tries>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns when a request of this address may be looked at; false when too many wait.
    pub(crate) async fn admit(&self, address: IpAddr) -> bool {
        let turns = {
            let tries = self.tries();
            let slowed = |tries: &&Tries| tries.wrong >= FREE && tries.since.elapsed() < WITHIN;
            let Some(tries) = tries.get(&address).filter(slowed) else {
                return true;
            };
            // One is held by the map.
            if Arc::strong_count(&tries.turns) > WAITING {
                return false;
            }
            Arc::clone(&tries.turns)
        };
        let _turn = turns.lock().await;
        tokio::time::sleep(TURN).await;
        true
    }

    pub(crate) fn wrong(&self, address: IpAddr) {
        let mut tries = self.tries();
        tries.retain(|_, tries| tries.since.elapsed() < WITHIN);
        let entry = tries.entry(address).or_insert_with(|| Tries {
            since: Instant::now(),
            wrong: 0,
            turns: Arc::default(),
        });
        entry.wrong += 1;
    }
}

#[cfg(test)]
mod tests {
    use tokio::task::JoinSet;
    use tokio::time::Instant as Clock;

    use super::*;

    async fn waited(guard: Arc<WrongTokens>, address: IpAddr) -> (bool, Duration) {
        let began = Clock::now();
        (guard.admit(address).await, began.elapsed())
    }

    #[tokio::test(start_paused = true)]
    async fn a_few_wrong_tokens_cost_nothing_and_more_take_turns() {
        let guard = Arc::new(WrongTokens::default());
        let (one, other) = (IpAddr::from([10, 0, 0, 1]), IpAddr::from([10, 0, 0, 2]));
        for _ in 0..FREE {
            assert_eq!(
                waited(Arc::clone(&guard), one).await,
                (true, Duration::ZERO)
            );
            guard.wrong(one);
        }
        assert_eq!(
            waited(Arc::clone(&guard), other).await,
            (true, Duration::ZERO)
        );
        let mut crowd = JoinSet::new();
        for _ in 0..=WAITING {
            crowd.spawn(waited(Arc::clone(&guard), one));
        }
        let mut answers = crowd.join_all().await;
        answers.sort();
        let mut expected = vec![(false, Duration::ZERO)];
        expected.extend((1..=WAITING as u32).map(|turn| (true, turn * TURN)));
        assert_eq!(answers, expected);
    }
}
