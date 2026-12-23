//! The workers that run outbox effects (`EffectWorker.ts`, turn start and control,
//! checkpoints, cleanup). Package E.
//!
//! DESIGN.md section 6: every effect has a time limit; an effect that owns a starting run
//! fails the run after 10 attempts; [`crate::model::ProviderErrorKind::NothingToInterrupt`]
//! succeeds; there is no poll.
// Signatures from package 0. Package E implements them and removes this line.
#![allow(unused_variables, dead_code)]

use std::sync::Arc;
use std::time::Duration;

// Checkpoint capture, restore and pruning.
use vanish_git as _;

use crate::Env;
use crate::dispatch::CommandSink;
use crate::model::{Effect, EffectLane, Error};
use crate::sessions::Sessions;

/// How much a lane runs at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneLimits {
    pub running: usize,
    pub hard_cap: usize,
    /// After this long a slot stops waiting and takes one above `running`.
    pub slot_wait: Duration,
}

#[must_use]
pub const fn lane_limits(lane: EffectLane) -> LaneLimits {
    let (running, hard_cap, slot_wait) = match lane {
        EffectLane::Control => (8, 16, 30),
        EffectLane::Turns => (20, 64, 10),
        EffectLane::Titles => (3, 3, 30),
        EffectLane::Housekeeping => (4, 8, 30),
    };
    LaneLimits {
        running,
        hard_cap,
        slot_wait: Duration::from_secs(slot_wait),
    }
}

pub struct Effects {
    env: Env,
    sessions: Arc<Sessions>,
    commands: Arc<dyn CommandSink>,
}

impl Effects {
    #[must_use]
    pub fn new(env: Env, sessions: Arc<Sessions>, commands: Arc<dyn CommandSink>) -> Self {
        Self {
            env,
            sessions,
            commands,
        }
    }

    /// Claims and runs effects until the future is dropped.
    pub async fn run(&self) -> Result<(), Error> {
        todo!("package E")
    }

    /// Runs one claimed effect without marking it. `will_retry` is false on its last attempt.
    pub async fn execute(&self, effect: &Effect, will_retry: bool) -> Result<(), Error> {
        todo!("package E")
    }
}
