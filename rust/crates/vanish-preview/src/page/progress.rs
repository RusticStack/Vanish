use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use super::PageError;

/// One action with its deadline and a log of what it tried.
pub struct Progress {
    action: &'static str,
    timeout: Duration,
    deadline: Instant,
    log: Mutex<Vec<String>>,
}

/// An action that retries for minutes repeats itself; its last lines are what is read.
const KEPT_LINES: usize = 2_000;

impl Progress {
    #[must_use]
    pub fn new(action: &'static str, timeout: Duration) -> Self {
        Self {
            action,
            timeout,
            deadline: Instant::now() + timeout,
            log: Mutex::default(),
        }
    }

    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }

    pub(crate) fn log(&self, line: impl Into<String>) {
        let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        if log.len() >= KEPT_LINES {
            log.drain(..KEPT_LINES / 2);
        }
        log.push(line.into());
    }

    /// # Errors
    /// Those of `work`, with the action's name, or a timeout with the log.
    pub async fn run<T>(
        &self,
        work: impl Future<Output = Result<T, PageError>>,
    ) -> Result<T, PageError> {
        match tokio::time::timeout_at(self.deadline, work).await {
            Ok(result) => result,
            Err(_) => Err(PageError::Timeout {
                message: format!("Timeout {}ms exceeded.", self.timeout.as_millis()),
                log: compressed(&self.log.lock().unwrap_or_else(PoisonError::into_inner)),
            }),
        }
        .map_err(|error| error.of(self.action))
    }
}

/// Playwright's `compressCallLog`: repeated lines once, with their count.
fn compressed(log: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = log;
    while !rest.is_empty() {
        let (length, count) = longest_repeat(rest);
        let (block, _) = rest.split_at(length);
        for (index, line) in block.iter().enumerate() {
            let text = line.trim_start();
            let indent = " ".repeat(2 + line.len() - text.len());
            let prefix = format!("{count} × ");
            lines.push(match (count, index) {
                (1, _) => format!("{indent}- {}", text.trim_end()),
                (_, 0) => format!("{indent}{prefix}{}", text.trim_end()),
                _ => format!(
                    "{indent}{}- {}",
                    " ".repeat(prefix.chars().count().saturating_sub(2)),
                    text.trim_end()
                ),
            });
        }
        rest = rest.get(length * count..).unwrap_or_default();
    }
    lines
}

/// The length and count of the repeated start of `log` that covers most of it.
fn longest_repeat(log: &[String]) -> (usize, usize) {
    let (mut best, mut best_count) = (1, 1);
    for length in 1..=log.len() / 2 {
        let first = log.get(..length);
        let count = 1 + log
            .chunks(length)
            .skip(1)
            .take_while(|chunk| Some(*chunk) == first)
            .count();
        if count > 1 && count * length > best * best_count {
            (best, best_count) = (length, count);
        }
    }
    (best, best_count)
}

#[cfg(test)]
mod tests {
    use super::compressed;

    #[test]
    fn repeated_lines_are_counted_as_playwright_does() {
        let log: Vec<String> = [
            "waiting for locator('button')",
            "  attempting click",
            "    element is not visible",
            "  attempting click",
            "    element is not visible",
        ]
        .map(str::to_owned)
        .to_vec();
        assert_eq!(
            compressed(&log),
            [
                "  - waiting for locator('button')",
                "    2 × attempting click",
                "        - element is not visible",
            ]
        );
    }
}
