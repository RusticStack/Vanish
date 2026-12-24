use serde_json::json;

use super::actions::Button;
use super::drag::Drag;
use super::keyboard::Held;
use super::{Page, PageError};
use crate::cdp::Ignored;

/// The agent's own keyboard and mouse on a page.
#[derive(Default)]
pub(crate) struct Input {
    pub(super) keyboard: Held,
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) button: Option<Button>,
    pub(super) drag: Option<Drag>,
}

/// See [`Page::mouse`].
pub struct Mouse<'a>(pub(super) &'a Page);

fn event(
    kind: &str,
    input: &Input,
    button: &str,
    buttons: u32,
    clicks: u32,
) -> serde_json::Value {
    json!({
        "type": kind,
        "button": button,
        "buttons": buttons,
        "x": input.x,
        "y": input.y,
        "modifiers": input.keyboard.mask(),
        "clickCount": clicks,
        "force": if buttons == 0 { 0.0 } else { 0.5 },
    })
}

impl Input {
    fn held(&self) -> (&'static str, u32) {
        self.button
            .map_or(("none", 0), |button| (button.name(), button.bit()))
    }
}

impl Mouse<'_> {
    fn send(
        &self,
        event: serde_json::Value,
    ) -> impl Future<Output = Result<(), PageError>> + Send + 'static + use<> {
        let sent = self
            .0
            .session()
            .call::<Ignored>("Input.dispatchMouseEvent", event);
        async move { Ok(sent.await.map(drop)?) }
    }

    /// Moves the pointer in `steps`, starting or going on with a drag when a button is down.
    ///
    /// # Errors
    /// When the page is gone.
    pub async fn move_to(&self, x: f64, y: f64, steps: u32) -> Result<(), PageError> {
        let mut input = self.0.0.input.lock().await;
        let (from_x, from_y) = (input.x, input.y);
        for step in 1..=steps.max(1) {
            let part = f64::from(step) / f64::from(steps.max(1));
            input.x = from_x + (x - from_x) * part;
            input.y = from_y + (y - from_y) * part;
            let (button, buttons) = input.held();
            let moved = event("mouseMoved", &input, button, buttons, 0);
            if input.drag.is_some() {
                input.drag_over(self.0).await?;
            } else if buttons == Button::Left.bit() {
                let moving = self.send(moved);
                input.start_drag(self.0, moving).await?;
            } else {
                self.send(moved).await?;
            }
        }
        Ok(())
    }

    /// # Errors
    /// When the page is gone.
    pub async fn down(&self) -> Result<(), PageError> {
        let mut input = self.0.0.input.lock().await;
        input.button = Some(Button::Left);
        if input.drag.is_some() {
            return Ok(());
        }
        let (button, buttons) = input.held();
        self.send(event("mousePressed", &input, button, buttons, 1))
            .await
    }

    /// # Errors
    /// When the page is gone.
    pub async fn up(&self) -> Result<(), PageError> {
        let mut input = self.0.0.input.lock().await;
        input.button = None;
        if input.drag.is_some() {
            return input.drop_drag(self.0).await;
        }
        self.send(event("mouseReleased", &input, "left", 0, 1)).await
    }

    /// Everything of a click is sent at once, so that a page that reacts to its first part cannot
    /// come between.
    ///
    /// # Errors
    /// When the page is gone.
    pub async fn click(
        &self,
        x: f64,
        y: f64,
        button: Button,
        clicks: u32,
    ) -> Result<(), PageError> {
        let mut input = self.0.0.input.lock().await;
        let (held, buttons) = input.held();
        input.x = x;
        input.y = y;
        let mut sent = vec![];
        let moved = event("mouseMoved", &input, held, buttons, 0);
        sent.push(self.send(moved));
        for count in 1..=clicks {
            sent.push(self.send(event(
                "mousePressed",
                &input,
                button.name(),
                button.bit(),
                count,
            )));
            sent.push(self.send(event("mouseReleased", &input, button.name(), 0, count)));
        }
        input.button = None;
        drop(input);
        for sent in sent {
            sent.await?;
        }
        Ok(())
    }
}

impl Page {
    #[must_use]
    pub fn mouse(&self) -> Mouse<'_> {
        Mouse(self)
    }

    #[must_use]
    pub fn keyboard(&self) -> super::Keyboard<'_> {
        super::Keyboard(self)
    }
}
