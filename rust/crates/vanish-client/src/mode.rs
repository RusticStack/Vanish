//! How much of the servers' state is followed, chosen by the app.

use std::time::Duration;

use tokio::sync::watch;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Mode {
    /// The app is in front: everything asked for is live.
    #[default]
    Foreground,
    /// A minimised window: the lists and notifications stay live, opened chats and feeds stop.
    Minimized,
    /// A phone in the background: one quiet connection per server that only receives
    /// notifications. Nothing wakes the client but that connection.
    Background(Quiet),
    /// A hidden phone with no notification service. Keep the local state and drop every socket.
    Parked,
}

/// The timing of the background connection, set by the platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quiet {
    /// Silence after which the client pings. The server is asked to stay quiet as long.
    pub keep_alive: Duration,
    /// Pauses before reconnecting, in order; the last one repeats. With none the client waits
    /// for [`crate::Wake`] or [`crate::Client::retry`].
    pub retry: Vec<Duration>,
}

impl Default for Quiet {
    fn default() -> Self {
        Self {
            keep_alive: Duration::from_secs(4 * 60),
            retry: [5, 30, 2 * 60, 10 * 60].map(Duration::from_secs).to_vec(),
        }
    }
}

impl Quiet {
    /// The pause after the `failures`th failure in a row.
    pub(crate) fn retry_after(&self, failures: u32) -> Option<Duration> {
        let index = usize::try_from(failures.saturating_sub(1)).unwrap_or(usize::MAX);
        self.retry.get(index).or_else(|| self.retry.last()).copied()
    }
}

impl Mode {
    pub(crate) fn is_foreground(&self) -> bool {
        *self == Self::Foreground
    }

    pub(crate) fn lists_live(&self) -> bool {
        matches!(self, Self::Foreground | Self::Minimized)
    }

    /// Whether notifications are wanted: nobody is looking.
    pub(crate) fn notifies(&self) -> bool {
        matches!(self, Self::Minimized | Self::Background(_))
    }

    pub(crate) fn accepts_socket(&self, quiet: Option<&Quiet>) -> bool {
        *self != Self::Parked && self.quiet() == quiet
    }

    pub(crate) fn quiet(&self) -> Option<&Quiet> {
        match self {
            Self::Background(quiet) => Some(quiet),
            Self::Foreground | Self::Minimized | Self::Parked => None,
        }
    }
}

/// Runs `work` only while the state, such as the mode, wants it. Otherwise the work is dropped,
/// and with it every timer and subscription it holds; it starts over when it is wanted again.
pub(crate) async fn while_wanted<T, W: Future<Output = ()>>(
    state: &watch::Sender<T>,
    wanted: fn(&T) -> bool,
    mut work: impl FnMut() -> W,
    mut paused: impl FnMut(),
) {
    let mut state = state.subscribe();
    loop {
        if state.wait_for(wanted).await.is_err() {
            return;
        }
        tokio::select! {
            () = work() => return,
            changed = state.wait_for(|state| !wanted(state)) => {
                if changed.is_err() {
                    return;
                }
            }
        }
        paused();
    }
}
