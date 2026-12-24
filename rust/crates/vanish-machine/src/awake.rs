//! Keeping the computer from sleeping while agents work. The screen may still turn off.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::runtime::Handle;

/// Bridges the pause between two runs, so that the computer does not sleep in a queue.
const GRACE: Duration = Duration::from_secs(60);

/// Dropping it lets the computer sleep again.
type Hold = Box<dyn Send>;

/// Keeps the computer awake while at least one guard exists, and for a minute after the last.
#[derive(Clone)]
pub struct KeepAwake {
    shared: Arc<Shared>,
}

struct Shared {
    start: Box<dyn Fn() -> Hold + Send + Sync>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    guards: usize,
    hold: Option<Hold>,
    /// Tells a release that somebody held on in the meantime.
    changes: u64,
}

/// Work that must not be interrupted by sleep. Drop it when the work has ended.
pub struct Awake {
    shared: Arc<Shared>,
    runtime: Handle,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for KeepAwake {
    fn default() -> Self {
        Self::new()
    }
}

impl KeepAwake {
    #[must_use]
    pub fn new() -> Self {
        Self::with(platform::hold)
    }

    fn with(start: impl Fn() -> Hold + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Shared {
                start: Box::new(start),
                state: Mutex::default(),
            }),
        }
    }

    /// Call it on a Tokio runtime.
    #[must_use]
    pub fn hold(&self) -> Awake {
        let mut state = self.shared.state();
        state.guards += 1;
        state.changes += 1;
        if state.hold.is_none() {
            state.hold = Some((self.shared.start)());
        }
        drop(state);
        Awake {
            shared: self.shared.clone(),
            runtime: Handle::current(),
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        let mut state = self.shared.state();
        state.guards -= 1;
        if state.guards > 0 {
            return;
        }
        let changes = state.changes;
        let shared = self.shared.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(GRACE).await;
            let mut state = shared.state();
            if state.changes == changes {
                state.hold = None;
            }
        });
    }
}

#[cfg(windows)]
mod platform {
    use std::sync::mpsc::{Sender, channel};

    /// The state belongs to a thread, so one is kept waiting for as long as it is held.
    pub(super) fn hold() -> super::Hold {
        let (sender, until) = channel::<()>();
        let thread = std::thread::Builder::new()
            .name("vanish-keep-awake".to_owned())
            .spawn(move || {
                if let Err(error) = crate::sys::keep_awake(true) {
                    tracing::warn!(%error, "cannot keep the computer awake");
                    return;
                }
                let _ = until.recv();
                let _ = crate::sys::keep_awake(false);
            });
        if let Err(error) = thread {
            tracing::warn!(%error, "cannot keep the computer awake");
        }
        let sender: Sender<()> = sender;
        Box::new(sender)
    }
}

#[cfg(unix)]
mod platform {
    use std::process::Stdio;
    use std::time::Duration;

    use tokio::process::Command;
    use tokio::task::AbortHandle;

    const FIRST_RETRY: Duration = Duration::from_secs(5);
    const LAST_RETRY: Duration = Duration::from_secs(600);

    struct Task(AbortHandle);

    impl Drop for Task {
        fn drop(&mut self) {
            self.0.abort();
        }
    }

    /// Runs the program that holds the lock and starts it again if it ends, less and less often: a
    /// system without logind has none to give.
    pub(super) fn hold() -> super::Hold {
        let task = tokio::spawn(async {
            let mut pause = FIRST_RETRY;
            loop {
                let ended = match command().spawn() {
                    // The pipe stays open in the child until it is dropped here.
                    Ok(mut child) => {
                        let input = child.stdin.take();
                        let status = child.wait().await.map(|status| status.to_string());
                        drop(input);
                        status
                    }
                    Err(error) => Err(error),
                };
                let reason = ended.unwrap_or_else(|error| error.to_string());
                tracing::warn!(reason, "cannot keep the computer awake");
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(LAST_RETRY);
            }
        });
        Box::new(Task(task.abort_handle()))
    }

    fn command() -> Command {
        let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        // Inside WSL, Windows decides about sleep. The script ends when its input closes, which
        // also happens when the server crashes.
        let mut command = if release.to_lowercase().contains("microsoft") {
            let mut command = Command::new("powershell.exe");
            command.args(["-NoProfile", "-NonInteractive", "-Command", WINDOWS_SCRIPT]);
            command
        } else {
            let mut command = Command::new("systemd-inhibit");
            command.args([
                "--what=sleep",
                "--who=Vanish",
                "--why=Agents are working",
                "--mode=block",
            ]);
            // Ends by itself when the server crashes.
            command.args([
                "sh",
                "-c",
                "while kill -0 \"$0\" 2>/dev/null; do sleep 5; done",
            ]);
            command.arg(std::process::id().to_string());
            command
        };
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command
    }

    const WINDOWS_SCRIPT: &str = "$t = Add-Type -Name Power -Namespace Vanish -PassThru \
        -MemberDefinition '[DllImport(\"kernel32.dll\")] public static extern uint \
        SetThreadExecutionState(uint f);'; [void]$t::SetThreadExecutionState([uint32]2147483649); \
        [void][Console]::In.ReadToEnd()";
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Held(Arc<AtomicUsize>);

    impl Drop for Held {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn one_hold_lasts_until_a_minute_after_the_last_guard() {
        let held = Arc::new(AtomicUsize::new(0));
        let starts = Arc::new(AtomicUsize::new(0));
        let (count, started) = (held.clone(), starts.clone());
        let awake = KeepAwake::with(move || {
            count.fetch_add(1, Ordering::SeqCst);
            started.fetch_add(1, Ordering::SeqCst);
            Box::new(Held(count.clone()))
        });
        let holds = || (held.load(Ordering::SeqCst), starts.load(Ordering::SeqCst));
        let wait = |seconds| tokio::time::sleep(Duration::from_secs(seconds));

        let (first, second) = (awake.hold(), awake.hold());
        drop(first);
        wait(120).await;
        assert_eq!(holds(), (1, 1));
        drop(second);
        wait(50).await;
        let third = awake.hold();
        wait(50).await;
        assert_eq!(holds(), (1, 1), "the next run came within the minute");
        drop(third);
        wait(59).await;
        assert_eq!(holds(), (1, 1));
        wait(2).await;
        assert_eq!(holds(), (0, 1));
        let _again = awake.hold();
        assert_eq!(holds(), (1, 2));
    }

    #[test]
    fn the_system_accepts_the_request() {
        #[cfg(windows)]
        std::thread::spawn(|| {
            crate::sys::keep_awake(true).unwrap();
            crate::sys::keep_awake(false).unwrap();
        })
        .join()
        .unwrap();
    }
}
