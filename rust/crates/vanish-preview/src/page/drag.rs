//! Drags with the browser's own drag and drop, as Playwright's `DragManager` does them.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::model::World;
use super::mouse::Input;
use super::{Page, PageError};
use crate::cdp::Ignored;

const INTERCEPTION: Duration = Duration::from_secs(5);

/// What is being dragged.
pub(crate) struct Drag(Value);

/// Takes the next intercepted drag of a page.
#[derive(Default)]
pub(crate) struct Interception(Mutex<Option<oneshot::Sender<Value>>>);

impl Interception {
    fn expect(&self) -> oneshot::Receiver<Value> {
        let (sender, receiver) = oneshot::channel();
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
        receiver
    }

    /// Called on the reading thread.
    pub(super) fn intercepted(&self, params: &RawValue) {
        #[derive(Deserialize)]
        struct Intercepted {
            data: Value,
        }
        let waiting = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(waiting) = waiting
            && let Ok(event) = serde_json::from_str::<Intercepted>(params.get())
        {
            // The move may have been given up.
            let _ = waiting.send(event.data);
        }
    }
}

impl Page {
    /// Calls a function in every frame that can answer now.
    async fn in_all_frames(&self, function: &str) -> Vec<bool> {
        let contexts: Vec<_> = {
            let model = self.model();
            model
                .tree()
                .into_iter()
                .filter_map(|key| {
                    let frame = model.frames.get(&key)?;
                    if frame.pending.is_some() {
                        return None;
                    }
                    frame.context(World::Own).cloned()
                })
                .collect()
        };
        let answers = contexts.into_iter().map(|context| async move {
            let bridge = context.bridge().await.ok()?;
            self.unless_stalled(context.frame, bridge.value::<Option<bool>>(function, vec![]))
                .await
                .ok()?
        });
        futures_util::future::join_all(answers)
            .await
            .into_iter()
            .map(|started| started == Some(true))
            .collect()
    }

    async fn drag_event(&self, kind: &str, input: &Input, data: &Value) -> Result<(), PageError> {
        self.session()
            .call::<Ignored>(
                "Input.dispatchDragEvent",
                json!({
                    "type": kind,
                    "x": input.x,
                    "y": input.y,
                    "data": data,
                    "modifiers": input.keyboard.mask(),
                }),
            )
            .await?;
        Ok(())
    }
}

impl Input {
    /// Moves with the button down, and takes over the drag that may start.
    pub(super) async fn start_drag(
        &mut self,
        page: &Page,
        moving: impl Future<Output = Result<(), PageError>>,
    ) -> Result<(), PageError> {
        page.in_all_frames("watchDrag").await;
        let intercepted = page.0.drags.expect();
        let intercept = |enabled: bool| {
            page.session()
                .call::<Ignored>("Input.setInterceptDrags", json!({ "enabled": enabled }))
        };
        intercept(true).await?;
        let moved = moving.await;
        let started = page.in_all_frames("dragStarted").await.contains(&true);
        // The browser hears of the drag after the page: until then it must still intercept.
        let data = if moved.is_ok() && started {
            let data = tokio::time::timeout(INTERCEPTION, intercepted).await;
            data.ok().and_then(Result::ok)
        } else {
            None
        };
        intercept(false).await?;
        moved?;
        if let Some(data) = data {
            page.drag_event("dragEnter", self, &data).await?;
            self.drag = Some(Drag(data));
        }
        Ok(())
    }

    pub(super) async fn drag_over(&self, page: &Page) -> Result<(), PageError> {
        match &self.drag {
            Some(Drag(data)) => page.drag_event("dragOver", self, data).await,
            None => Ok(()),
        }
    }

    pub(super) async fn drop_drag(&mut self, page: &Page) -> Result<(), PageError> {
        match self.drag.take() {
            Some(Drag(data)) => page.drag_event("drop", self, &data).await,
            None => Ok(()),
        }
    }

    pub(super) async fn cancel_drag(&mut self, page: &Page) -> Result<bool, PageError> {
        if self.drag.take().is_none() {
            return Ok(false);
        }
        let nothing = json!({ "items": [], "dragOperationsMask": 65535 });
        page.drag_event("dragCancel", self, &nothing).await?;
        Ok(true)
    }
}
