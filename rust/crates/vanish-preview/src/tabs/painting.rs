//! Stops the frames of a page nobody needs. A headless page draws on the processor whether or not
//! anyone sees it. Hidden like a tab in the background, its timers and sockets go on.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use serde::Deserialize;
use serde_json::json;
use tokio::runtime::Handle;
use tokio::task::AbortHandle;

use super::NAVIGATION_TIMEOUT;
use crate::cdp::Nothing;
use crate::page::{Page, WaitUntil};

/// How long a page nobody needs still draws.
pub(super) const UNWATCHED: Duration = Duration::from_secs(2 * 60);
/// What a page put off while it was hidden: animations, observers, and what it asks its server for
/// once it is seen. An agent then finds the page as if it had never stopped.
const CATCH_UP_FRAMES: u32 = 30;
const CATCH_UP: Duration = Duration::from_secs(2);

#[derive(Default)]
struct State {
    /// How many viewers, actions and recordings need the page now.
    needs: usize,
    timer: Option<AbortHandle>,
    hidden: Option<Hidden>,
    caught_up: Option<Shared<BoxFuture<'static, ()>>>,
}

struct Hidden {
    window: i64,
    /// Such a page is not minimized, and "normal" would take it out of that.
    fullscreen: bool,
}

pub(crate) struct Painting {
    page: Page,
    /// How long nobody needed it when it stops.
    after: Duration,
    runtime: Handle,
    state: Mutex<State>,
}

/// While one is held the page draws.
pub(crate) struct Needed(Arc<Painting>);

impl Painting {
    pub(super) fn new(page: Page, after: Duration, runtime: Handle) -> Arc<Self> {
        let painting = Arc::new(Self {
            page,
            after,
            runtime,
            state: Mutex::default(),
        });
        // Nobody may ever look at it.
        drop(painting.need());
        painting
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The page draws from now on: what is sent to it next finds it so.
    pub(crate) fn need(self: &Arc<Self>) -> Needed {
        let mut state = self.state();
        state.needs += 1;
        if let Some(timer) = state.timer.take() {
            timer.abort();
        }
        if let Some(hidden) = state.hidden.take() {
            if !hidden.fullscreen {
                self.set_window(hidden.window, "normal");
            }
            self.emulate_focus(true);
            let page = self.page.clone();
            let catching_up = self.runtime.spawn(async move {
                let _ = tokio::time::timeout(CATCH_UP, catch_up(&page)).await;
            });
            state.caught_up = Some(catching_up.map(drop).boxed().shared());
        }
        drop(state);
        Needed(Arc::clone(self))
    }

    /// Waits until the page has done what it put off.
    pub(crate) async fn caught_up(&self) {
        let catching_up = self.state().caught_up.clone();
        if let Some(catching_up) = catching_up {
            catching_up.await;
        }
    }

    /// Chromium counts the emulated focus as somebody who looks. Only the session that turned it on
    /// can turn it off.
    fn emulate_focus(&self, enabled: bool) {
        self.page.session().post(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": enabled }),
        );
    }

    fn set_window(&self, window: i64, state: &str) {
        self.page.session().post(
            "Browser.setWindowBounds",
            json!({ "windowId": window, "bounds": { "windowState": state } }),
        );
    }

    async fn stop(this: Weak<Self>, after: Duration) {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Target {
            window_id: i64,
        }
        #[derive(Deserialize)]
        struct Window {
            bounds: Bounds,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Bounds {
            window_state: Option<String>,
        }

        tokio::time::sleep(after).await;
        let Some(painting) = this.upgrade() else {
            return;
        };
        let session = painting.page.session();
        let target = session.call::<Target>("Browser.getWindowForTarget", Nothing {});
        // A page that is gone draws nothing.
        let Ok(Target { window_id }) = target.await else {
            return;
        };
        let window = {
            let mut state = painting.state();
            if state.needs > 0 {
                return;
            }
            state.hidden = Some(Hidden {
                window: window_id,
                fullscreen: false,
            });
            painting.emulate_focus(false);
            painting.set_window(window_id, "minimized");
            session.call::<Window>("Browser.getWindowBounds", json!({ "windowId": window_id }))
        };
        let fullscreen = window
            .await
            .is_ok_and(|window| window.bounds.window_state.as_deref() == Some("fullscreen"));
        if let Some(hidden) = &mut painting.state().hidden {
            hidden.fullscreen = fullscreen;
        }
    }
}

impl Drop for Needed {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.needs -= 1;
        if state.needs == 0 {
            let stop = Painting::stop(Arc::downgrade(&self.0), self.0.after);
            state.timer = Some(self.0.runtime.spawn(stop).abort_handle());
        }
    }
}

async fn catch_up(page: &Page) {
    if page.settle(CATCH_UP_FRAMES).await.is_err() {
        // It loaded again, as Vite's pages do when their server comes back.
        let _ = page
            .wait_for_load(WaitUntil::Load, NAVIGATION_TIMEOUT)
            .await;
        let _ = page.settle(2).await;
    }
}
