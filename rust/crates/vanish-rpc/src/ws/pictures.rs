//! How many pictures may be under way to a viewer that acknowledges each one.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

const IN_FLIGHT: usize = 6;
const STALE: Duration = Duration::from_secs(2);
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const TO_SWITCH: u32 = 2;

#[derive(Debug)]
struct Sent {
    at: Instant,
    probe: bool,
}

/// Whether a viewer's link is fast: it carries a picture in less time than pictures arrive, so
/// several can be under way without one waiting behind another. An empty message sent ahead of a
/// picture on an idle link returns in the link's latency; what the picture takes beyond that is
/// its transfer time. Any other link gets one picture at a time.
#[derive(Debug, Default)]
pub struct PictureWindow {
    in_flight: VecDeque<Sent>,
    last_ack: Option<Instant>,
    latency: Option<Duration>,
    fast: bool,
    contrary: u32,
}

impl PictureWindow {
    fn forget_stale(&mut self, now: Instant) {
        if self
            .last_ack
            .is_some_and(|at| now.duration_since(at) <= STALE)
        {
            return;
        }
        self.latency = None;
        self.fast = false;
        self.contrary = 0;
    }

    pub fn can_send(&mut self, now: Instant) -> bool {
        self.forget_stale(now);
        self.in_flight.is_empty()
            || self.fast && self.in_flight.iter().filter(|sent| !sent.probe).count() < IN_FLIGHT
    }

    /// Notes a picture that goes now. True when an empty message has to go ahead of it.
    pub fn sent(&mut self, now: Instant) -> bool {
        let probe = self.in_flight.is_empty();
        if probe {
            self.in_flight.push_back(Sent {
                at: now,
                probe: true,
            });
        }
        self.in_flight.push_back(Sent {
            at: now,
            probe: false,
        });
        probe
    }

    /// Whether a picture was acknowledged, not an empty message.
    pub fn acked(&mut self, now: Instant) -> bool {
        let Some(sent) = self.in_flight.pop_front() else {
            return false;
        };
        self.forget_stale(now);
        self.last_ack = Some(now);
        let round_trip = now.duration_since(sent.at);
        if sent.probe {
            self.latency = Some(round_trip);
            return false;
        }
        let Some(latency) = self.latency else {
            return true;
        };
        // One picture does not decide: a late answer is not a slow link, and an empty message whose
        // answer was held up until its picture arrived makes a slow link look fast.
        if (round_trip.saturating_sub(latency) <= FRAME_INTERVAL) == self.fast {
            self.contrary = 0;
        } else {
            self.contrary += 1;
            if self.contrary >= TO_SWITCH {
                self.fast = !self.fast;
                self.contrary = 0;
            }
        }
        true
    }

    #[must_use]
    pub fn is_fast(&self) -> bool {
        self.fast
    }
}
