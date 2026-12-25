//! What thread search remembers of the opens of a thread (`recordThreadOpen`): how often it was
//! opened, weighted by age.

use vanish_contracts::{DateTimeUtc, OrchestrationV2ThreadOpens};

const DAY_MS: f64 = 86_400_000.0;
/// The weight of an open halves in this time.
const HALF_LIFE_MS: f64 = 14.0 * DAY_MS;
/// Opens closer together count once.
const DEDUPE_MS: f64 = 600_000.0;

/// The opens after one at `now`.
pub(super) fn record(
    previous: Option<&OrchestrationV2ThreadOpens>,
    now: DateTimeUtc,
) -> OrchestrationV2ThreadOpens {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a time in milliseconds is below 2^53"
    )]
    let at = now.epoch_millis() as f64;
    let Some(previous) = previous else {
        return OrchestrationV2ThreadOpens {
            opened_at: at,
            scored_at: None,
            score: 1.0,
            picks: Vec::new(),
        };
    };
    let opened_at = previous.opened_at.max(at);
    let scored_at = previous.scored_at.unwrap_or(previous.opened_at);
    let differs = |time: f64| (time.to_bits() != opened_at.to_bits()).then_some(time);
    if at - scored_at < DEDUPE_MS {
        return OrchestrationV2ThreadOpens {
            opened_at,
            scored_at: differs(scored_at).or(previous.scored_at),
            score: previous.score,
            picks: Vec::new(),
        };
    }
    let age = (at - scored_at).max(0.0);
    OrchestrationV2ThreadOpens {
        opened_at,
        scored_at: differs(at),
        score: previous.score * (-age / HALF_LIFE_MS).exp2() + 1.0,
        picks: Vec::new(),
    }
}
