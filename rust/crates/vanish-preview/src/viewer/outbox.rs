//! What waits to be sent to a viewer. Messages keep their order; of the pictures only the newest
//! waits, so an answer never queues behind stale ones on a slow link.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;
use vanish_preview_wire::stream::FromServer;

use super::End;

/// A viewer that reads nothing gets at most this much of its past.
const MESSAGES: usize = 64;

const IN_FLIGHT: usize = 6;
const STALE: Duration = Duration::from_secs(2);
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const TO_SWITCH: u32 = 2;

pub(super) struct Picture {
    pub(super) data: Arc<[u8]>,
    /// The browser waits for its acknowledgement under this number.
    pub(super) ack: Option<i64>,
}

struct Sent {
    at: Instant,
    probe: bool,
}

/// Whether a viewer's link is fast: it carries a picture in less time than pictures arrive, so
/// several can be under way without one waiting behind another. An empty message sent ahead of a
/// picture on an idle link returns in the link's latency; what the picture takes beyond that is
/// its transfer time. Any other link gets one picture at a time.
#[derive(Default)]
struct Window {
    in_flight: VecDeque<Sent>,
    last_ack: Option<Instant>,
    latency: Option<Duration>,
    fast: bool,
    contrary: u32,
}

impl Window {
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

    fn can_send(&mut self, now: Instant) -> bool {
        self.forget_stale(now);
        self.in_flight.is_empty()
            || self.fast && self.in_flight.iter().filter(|sent| !sent.probe).count() < IN_FLIGHT
    }

    /// Whether a picture was acknowledged, not a probe.
    fn acked(&mut self, now: Instant) -> bool {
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
}

#[derive(Default)]
pub(super) struct Outbox {
    messages: VecDeque<FromServer>,
    picture: Option<Picture>,
    window: Window,
    /// The acknowledgement of each picture under way; none once the browser has it.
    held: VecDeque<Option<i64>>,
    end: Option<End>,
}

/// What goes over the link now.
#[derive(Default)]
pub(super) struct Sending {
    pub(super) messages: VecDeque<FromServer>,
    /// An empty message goes first: it times the link.
    pub(super) probe: bool,
    pub(super) picture: Option<Arc<[u8]>>,
    /// What the browser may be told at once.
    pub(super) release: Option<i64>,
    pub(super) end: Option<End>,
}

impl Outbox {
    pub(super) fn push(&mut self, message: FromServer) {
        let state = matches!(
            message,
            FromServer::Control { .. } | FromServer::Viewport { .. }
        );
        if state {
            // Only the last one counts, and without it the viewer cannot place its input.
            let kind = std::mem::discriminant(&message);
            self.messages
                .retain(|waiting| std::mem::discriminant(waiting) != kind);
        }
        if self.messages.len() >= MESSAGES {
            let missable = matches!(
                message,
                FromServer::Pointer(_)
                    | FromServer::Probe { .. }
                    | FromServer::Clipboard { .. }
                    | FromServer::Popup { .. }
                    | FromServer::Download { .. }
            );
            if missable {
                return;
            }
            let oldest = self.messages.iter().position(|waiting| {
                !matches!(
                    waiting,
                    FromServer::Control { .. } | FromServer::Viewport { .. }
                )
            });
            if let Some(oldest) = oldest {
                self.messages.remove(oldest);
            }
        }
        self.messages.push_back(message);
    }

    /// Keeps a picture to send. Answers what the browser may be told of the one it replaces.
    pub(super) fn put(&mut self, picture: Picture) -> Option<i64> {
        self.picture.replace(picture).and_then(|older| older.ack)
    }

    /// Drops the picture that waits.
    pub(super) fn clear(&mut self) -> Option<i64> {
        self.picture.take().and_then(|picture| picture.ack)
    }

    pub(super) fn end(&mut self, end: End) {
        self.end.get_or_insert(end);
    }

    pub(super) fn has_ended(&self) -> bool {
        self.end.is_some()
    }

    /// The viewer drew a picture. Answers what the browser may be told now.
    pub(super) fn acked(&mut self, now: Instant) -> Option<i64> {
        if self.window.acked(now) {
            self.held.pop_front().flatten()
        } else {
            None
        }
    }

    pub(super) fn take(&mut self, now: Instant) -> Sending {
        let mut sending = Sending {
            messages: std::mem::take(&mut self.messages),
            end: self.end,
            ..Sending::default()
        };
        if self.picture.is_some() && self.window.can_send(now) {
            let picture = self.picture.take();
            sending.probe = self.window.in_flight.is_empty();
            if sending.probe {
                self.window.in_flight.push_back(Sent {
                    at: now,
                    probe: true,
                });
            }
            self.window.in_flight.push_back(Sent {
                at: now,
                probe: false,
            });
            if let Some(picture) = picture {
                // On a fast link the browser goes on at once: waiting for the viewer would cap it at
                // the pictures it leaves unacknowledged per round trip.
                if self.window.fast {
                    sending.release = picture.ack;
                    self.held.push_back(None);
                } else {
                    self.held.push_back(picture.ack);
                }
                sending.picture = Some(picture.data);
            }
        }
        sending
    }
}

#[cfg(test)]
mod tests {
    use vanish_preview_wire::stream::{Pointer, PointerPhase};

    use super::*;

    fn picture(number: u8) -> Picture {
        Picture {
            data: Arc::from([number]),
            ack: Some(i64::from(number)),
        }
    }

    #[test]
    fn a_slow_link_gets_one_picture_at_a_time_and_only_the_newest() {
        let mut outbox = Outbox::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!(outbox.put(picture(1)), None);
        let sent = outbox.take(at(0));
        assert!(sent.probe);
        assert_eq!(sent.picture.as_deref(), Some(&[1_u8][..]));
        assert_eq!(sent.release, None);
        assert_eq!(outbox.put(picture(2)), None);
        assert!(outbox.take(at(10)).picture.is_none());
        assert_eq!(outbox.put(picture(3)), Some(2), "the browser goes on without it");
        assert_eq!(outbox.acked(at(20)), None, "the probe");
        assert!(outbox.take(at(20)).picture.is_none());
        assert_eq!(outbox.acked(at(200)), Some(1));
        let sent = outbox.take(at(200));
        assert_eq!(sent.picture.as_deref(), Some(&[3_u8][..]));
    }

    #[test]
    fn a_fast_link_carries_several() {
        let mut outbox = Outbox::default();
        let start = Instant::now();
        let mut now = start;
        for number in 0..3 {
            outbox.put(picture(number));
            assert!(outbox.take(now).picture.is_some());
            now += Duration::from_millis(5);
            outbox.acked(now);
            outbox.acked(now);
            now += Duration::from_millis(28);
        }
        for number in 10..16 {
            outbox.put(picture(number));
            let sent = outbox.take(now);
            assert_eq!(sent.release, Some(i64::from(number)));
        }
        outbox.put(picture(20));
        assert!(outbox.take(now).picture.is_none(), "six are under way");
        now += Duration::from_secs(3);
        outbox.acked(now);
        assert!(
            outbox.take(now).picture.is_none(),
            "a link that was silent is measured again"
        );
    }

    #[test]
    fn a_stalled_viewer_keeps_what_it_needs() {
        let mut outbox = Outbox::default();
        let control = |generation| FromServer::Control {
            can_operate: true,
            controller: vanish_preview_wire::stream::Controller::You,
            generation,
            dialog: None,
        };
        outbox.push(control(1));
        for number in 0..100 {
            outbox.push(FromServer::FileChooserClosed {
                id: number.to_string(),
            });
        }
        outbox.push(FromServer::Pointer(Pointer {
            phase: PointerPhase::Move,
            x: 0.0,
            y: 0.0,
            sequence: 1,
        }));
        outbox.push(control(2));
        let sent = outbox.take(Instant::now()).messages;
        assert_eq!(sent.len(), MESSAGES);
        assert_eq!(sent.back(), Some(&control(2)));
        assert_eq!(
            sent.front(),
            Some(&FromServer::FileChooserClosed {
                id: "37".to_owned()
            })
        );
    }
}
