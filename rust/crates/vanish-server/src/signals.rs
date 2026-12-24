//! What tells the server to stop: Ctrl+C, SIGTERM, the console or the session ending, or the
//! program that started it going away.

use std::io::Read as _;
use std::sync::Arc;
#[cfg(windows)]
use std::time::Duration;

use tokio::sync::watch;

/// Windows ends a process about five seconds after it was told.
#[cfg(windows)]
const FINISH_WITHIN: Duration = Duration::from_millis(4500);

pub(crate) struct Stop {
    requested: watch::Receiver<Option<&'static str>>,
    finished: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

impl Stop {
    /// Starts listening. Call it inside the runtime.
    pub(crate) fn listen(with_parent: bool) -> Self {
        let (tell, requested) = watch::channel(None);
        let tell = Arc::new(tell);
        let finished = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        system(&tell);
        #[cfg(windows)]
        {
            let tell = Arc::clone(&tell);
            let finished = Arc::clone(&finished);
            crate::session_end::watch(move || {
                tell.send_replace(Some("the Windows session ends"));
                // Windows ends the process when this returns.
                if let Ok(done) = finished.0.lock() {
                    let _ = finished
                        .1
                        .wait_timeout_while(done, FINISH_WITHIN, |done| !*done);
                }
            });
        }
        if with_parent {
            std::thread::spawn(move || {
                let mut input = std::io::stdin().lock();
                let mut discard = [0; 256];
                while matches!(input.read(&mut discard), Ok(count) if count > 0) {}
                tell.send_replace(Some("the program that started it has ended"));
            });
        }
        Self {
            requested,
            finished,
        }
    }

    /// Waits until the server should stop, and says why.
    pub(crate) async fn requested(&self) -> &'static str {
        let mut requested = self.requested.clone();
        match requested.wait_for(Option::is_some).await {
            Ok(why) => why.unwrap_or_default(),
            // Nothing is left that could ask.
            Err(_) => std::future::pending().await,
        }
    }

    /// Lets the system go on once everything is saved.
    pub(crate) fn finished(&self) {
        if let Ok(mut done) = self.finished.0.lock() {
            *done = true;
            self.finished.1.notify_all();
        }
    }
}

type Tell = Arc<watch::Sender<Option<&'static str>>>;

#[cfg(windows)]
fn system(tell: &Tell) {
    use tokio::signal::windows;

    macro_rules! on {
        ($signal:ident, $why:literal) => {
            match windows::$signal() {
                Ok(mut signal) => {
                    let tell = Arc::clone(tell);
                    tokio::spawn(async move {
                        if signal.recv().await.is_some() {
                            tell.send_replace(Some($why));
                        }
                    });
                }
                Err(error) => tracing::warn!(%error, "cannot listen for a console signal"),
            }
        };
    }
    on!(ctrl_c, "Ctrl+C");
    on!(ctrl_break, "Ctrl+Break");
    on!(ctrl_close, "the console was closed");
    on!(ctrl_logoff, "the user signs out");
    on!(ctrl_shutdown, "Windows shuts down");
}

#[cfg(unix)]
fn system(tell: &Tell) {
    use tokio::signal::unix::{SignalKind, signal};

    let mut kinds = vec![
        (SignalKind::interrupt(), "Ctrl+C"),
        (SignalKind::terminate(), "SIGTERM"),
    ];
    // A server started with `nohup` runs on when its terminal closes.
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        kinds.push((SignalKind::hangup(), "the terminal was closed"));
    }
    for (kind, why) in kinds {
        match signal(kind) {
            Ok(mut signal) => {
                let tell = Arc::clone(tell);
                tokio::spawn(async move {
                    if signal.recv().await.is_some() {
                        tell.send_replace(Some(why));
                    }
                });
            }
            Err(error) => tracing::warn!(%error, "cannot listen for a signal"),
        }
    }
}
