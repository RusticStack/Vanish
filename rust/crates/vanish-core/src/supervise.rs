//! Loops that must not end while the server runs: one that fails or panics is started again.

use std::any::Any;
use std::fmt::Display;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::task::Poll;
use std::time::Duration;

use tokio::time::Instant;

const FIRST_PAUSE: Duration = Duration::from_secs(1);
const LONGEST_PAUSE: Duration = Duration::from_secs(5 * 60);
/// A loop that ran this long has recovered: its next failure is a new one.
const RECOVERED_AFTER: Duration = Duration::from_secs(10 * 60);

/// How often a loop failed in a row.
struct Failures {
    pause: Duration,
    said: Option<String>,
}

impl Failures {
    const fn new() -> Self {
        Self {
            pause: FIRST_PAUSE,
            said: None,
        }
    }

    /// How long to wait before the next start, and whether the log does not know this failure yet.
    fn next(&mut self, ran: Duration, error: &str) -> (Duration, bool) {
        if ran >= RECOVERED_AFTER {
            *self = Self::new();
        }
        let pause = self.pause;
        self.pause = (pause * 2).min(LONGEST_PAUSE);
        let is_new = self.said.as_deref() != Some(error);
        if is_new {
            self.said = Some(error.to_owned());
        }
        (pause, is_new)
    }
}

/// Runs `start` until it ends with `Ok`. After an error or a panic it runs again, after a pause
/// that grows; a failure that repeats is said once in the log. Dropping the future ends the work.
///
/// `start` has to find again by itself what the last run knew.
pub async fn keep<W, E>(what: &'static str, mut start: impl FnMut() -> W)
where
    W: Future<Output = Result<(), E>>,
    E: Display,
{
    let mut failures = Failures::new();
    loop {
        let began = Instant::now();
        let error = match caught(async { start().await }).await {
            Ok(Ok(())) => return,
            Ok(Err(error)) => error.to_string(),
            Err(panic) => format!("it panicked: {}", text(&*panic)),
        };
        let (pause, is_new) = failures.next(began.elapsed(), &error);
        let seconds = pause.as_secs();
        if is_new {
            tracing::error!(error, "{what}: stopped, starts again in {seconds} s");
        } else {
            tracing::debug!(error, "{what}: stopped again, starts again in {seconds} s");
        }
        tokio::time::sleep(pause).await;
    }
}

/// The output of `work`, or what it panicked with. Not a task of its own, so that dropping it
/// ends the work at once.
async fn caught<T>(work: impl Future<Output = T>) -> Result<T, Box<dyn Any + Send>> {
    let mut work = std::pin::pin!(work);
    std::future::poll_fn(|context| {
        // After a panic it is dropped and never polled again.
        match catch_unwind(AssertUnwindSafe(|| work.as_mut().poll(context))) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(output)) => Poll::Ready(Ok(output)),
            Err(panic) => Poll::Ready(Err(panic)),
        }
    })
    .await
}

fn text(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_loop_that_fails_or_panics_runs_again_until_it_ends() {
        let (mut runs, began) = (0, Instant::now());
        keep("test", || {
            runs += 1;
            let run = runs;
            async move {
                tokio::task::yield_now().await;
                assert!(run != 2, "the second run");
                if run < 4 { Err("no") } else { Ok(()) }
            }
        })
        .await;
        assert_eq!(runs, 4);
        // 1, 2 and 4 seconds.
        assert_eq!(began.elapsed().as_secs(), 7);
    }

    #[test]
    fn the_pause_grows_to_its_limit_and_a_repeated_failure_is_said_once() {
        let mut failures = Failures::new();
        let short = Duration::from_secs(1);
        assert_eq!(failures.next(short, "a"), (FIRST_PAUSE, true));
        assert_eq!(failures.next(short, "a"), (FIRST_PAUSE * 2, false));
        assert_eq!(failures.next(short, "b"), (FIRST_PAUSE * 4, true));
        for _ in 0..20 {
            failures.next(short, "b");
        }
        assert_eq!(failures.next(short, "b"), (LONGEST_PAUSE, false));
        assert_eq!(failures.next(RECOVERED_AFTER, "b"), (FIRST_PAUSE, true));
    }
}
