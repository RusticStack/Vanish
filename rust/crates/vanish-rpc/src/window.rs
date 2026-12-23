//! How many chunks of a stream the server sends before it waits for an `Ack`. Mirrors Effect's
//! one-chunk latch and `apps/server/src/terminal/OutputProtocol.ts`.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

/// The largest number of chunks a client may acknowledge with one `Ack`.
pub(crate) const MAX_ACK_WINDOW: u32 = 4;
const MAX_PENDING_CHUNKS: usize = 8;
const MAX_PENDING_BYTES: f64 = 64.0 * 1024.0;
// A byte window starts at `MAX_PENDING_BYTES` and grows with the link, up to these.
const MAX_WINDOW_CHUNKS: usize = 64;
const MAX_WINDOW_BYTES: f64 = 1024.0 * 1024.0;
// The longest a byte-windowed stream may queue on the link: other responses wait behind it.
const MAX_LINK_QUEUE: Duration = Duration::from_millis(60);
// Charge each chunk an envelope so tiny ones cannot bypass the byte budget.
const CHUNK_OVERHEAD: usize = 128;

/// How a stream is paced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pacing {
    /// One chunk in flight for a client that acknowledges every chunk, eight for one that
    /// acknowledges in batches.
    #[default]
    Standard,
    /// Eight chunks in flight for every client. For the server config, shell and thread
    /// streams, where one round trip per chunk would stall synchronization.
    Pipelined,
    /// Capped by bytes, adapting to the speed of the link, and every chunk is acknowledged. For
    /// terminal output, which comes as many small chunks.
    Bytes,
}

#[derive(Debug)]
struct Sent {
    bytes: f64,
    at: Instant,
    /// Bytes in flight once this chunk was sent.
    in_flight: f64,
}

#[derive(Debug)]
struct Link {
    limit: f64,
    round_trip: Option<Duration>,
    acked_at: Option<Instant>,
    in_flight: f64,
}

#[derive(Debug)]
pub(crate) struct Window {
    sent: VecDeque<Sent>,
    /// `Some` for a byte window.
    link: Option<Link>,
    max_chunks: usize,
    released_per_ack: usize,
}

impl Window {
    /// `ack_window` is how many chunks the client acknowledges at once.
    pub(crate) fn new(pacing: Pacing, ack_window: u32) -> Self {
        let ack_window = ack_window.clamp(1, MAX_ACK_WINDOW);
        let batched = ack_window as usize;
        let (max_chunks, released_per_ack) = match pacing {
            Pacing::Bytes => (MAX_WINDOW_CHUNKS, 1),
            Pacing::Standard if ack_window == 1 => (1, 1),
            Pacing::Standard | Pacing::Pipelined => (MAX_PENDING_CHUNKS, batched),
        };
        Self {
            sent: VecDeque::new(),
            link: (pacing == Pacing::Bytes).then_some(Link {
                limit: MAX_PENDING_BYTES,
                round_trip: None,
                acked_at: None,
                in_flight: 0.0,
            }),
            max_chunks,
            released_per_ack,
        }
    }

    pub(crate) fn is_full(&self) -> bool {
        self.sent.len() >= self.max_chunks
            || self
                .link
                .as_ref()
                .is_some_and(|link| link.in_flight >= link.limit)
    }

    pub(crate) fn record_send(&mut self, frame_bytes: usize, now: Instant) {
        let mut chunk = Sent {
            bytes: 0.0,
            at: now,
            in_flight: 0.0,
        };
        if let Some(link) = &mut self.link {
            // The link can change while a stream is quiet, so the next output measures it again.
            let quiet = link
                .acked_at
                .is_none_or(|at| now.duration_since(at) > MAX_LINK_QUEUE);
            if self.sent.is_empty() && quiet {
                link.limit = MAX_PENDING_BYTES;
                link.round_trip = None;
            }
            chunk.bytes = (frame_bytes + CHUNK_OVERHEAD) as f64;
            link.in_flight += chunk.bytes;
            chunk.in_flight = link.in_flight;
        }
        self.sent.push_back(chunk);
    }

    pub(crate) fn record_ack(&mut self, now: Instant) {
        let Some(link) = &mut self.link else {
            let released = self.released_per_ack.min(self.sent.len());
            self.sent.drain(..released);
            return;
        };
        // The bytes in flight over the time until their Ack is a rate the link can carry. The
        // window holds that rate for one round trip, which keeps a distant client's link busy,
        // and a queue of at most another, so a nearby client gets no more than it needs.
        let Some(chunk) = self.sent.pop_front() else {
            return;
        };
        link.in_flight -= chunk.bytes;
        link.acked_at = Some(now);
        let elapsed = now.duration_since(chunk.at).max(Duration::from_nanos(1));
        let round_trip = link.round_trip.map_or(elapsed, |best| best.min(elapsed));
        link.round_trip = Some(round_trip);
        let queue = round_trip.min(MAX_LINK_QUEUE);
        let carried = chunk.in_flight / elapsed.as_secs_f64() * (round_trip + queue).as_secs_f64();
        let limit = if carried > chunk.in_flight {
            link.limit.max(carried)
        } else {
            link.limit.min(carried)
        };
        link.limit = limit.clamp(MAX_PENDING_BYTES, MAX_WINDOW_BYTES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window case of `OutputProtocol.test.ts` that needs exact timing.
    #[test]
    fn grows_a_byte_window_on_prompt_acks_and_shrinks_it_on_late_ones_or_a_pause() {
        const CHUNK: usize = 32 * 1024;
        let mut window = Window::new(Pacing::Bytes, 4);
        let mut now = Instant::now();
        let fill = |window: &mut Window, now: Instant| {
            while !window.is_full() {
                window.record_send(CHUNK, now);
            }
            window.sent.len()
        };
        let round_trip = |window: &mut Window, now: &mut Instant, delay: u64| {
            let in_flight = fill(window, *now);
            *now += Duration::from_millis(delay);
            for _ in 0..in_flight {
                window.record_ack(*now);
            }
        };

        assert_eq!(fill(&mut window, now), 2);
        for _ in 0..5 {
            round_trip(&mut window, &mut now, 10);
        }
        assert_eq!(fill(&mut window, now), 32);
        round_trip(&mut window, &mut now, 1000);
        round_trip(&mut window, &mut now, 1000);
        assert_eq!(fill(&mut window, now), 2);

        for _ in 0..5 {
            round_trip(&mut window, &mut now, 10);
        }
        now += Duration::from_millis(100);
        assert_eq!(fill(&mut window, now), 2);
    }
}
