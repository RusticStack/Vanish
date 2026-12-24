//! What a user does to an element, with the checks Playwright makes before it: the element must be
//! there, visible, still, enabled, and the one the pointer reaches.

use serde::Deserialize;
use serde_json::{Value, json};

use super::bridge::{Element, Handle};
use super::model::{FrameKey, MAIN};
use super::selectors::{Found, Pauses, Selector};
use super::{Page, PageError, Progress};
use crate::cdp::{CdpError, Ignored};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Middle => "middle",
        }
    }

    pub(super) fn bit(self) -> u32 {
        match self {
            Self::Left => 1,
            Self::Right => 2,
            Self::Middle => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Why an element did not take an action yet.
#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Detached,
    NotVisible,
    NotInViewport,
    OptionsNotFound,
    OptionNotEnabled,
    Covered(String),
    Missing(String),
}

enum Halt {
    Refused(Refusal),
    Failed(PageError),
}

impl From<PageError> for Halt {
    /// A document that went away took the element with it.
    fn from(error: PageError) -> Self {
        if error.may_retry() {
            Self::Refused(Refusal::Detached)
        } else {
            Self::Failed(error)
        }
    }
}

impl From<CdpError> for Halt {
    fn from(error: CdpError) -> Self {
        PageError::from(error).into()
    }
}

impl From<Refusal> for Halt {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl Halt {
    /// For an action on an element that was found before: a new one is not looked for.
    fn fixed(self) -> PageError {
        match self {
            Self::Failed(error) => error,
            Self::Refused(_) => {
                PageError::Element("Element is not attached to the DOM".to_owned())
            }
        }
    }
}

/// Reads the answers of the injected script: a refusal, or something of the caller's.
fn accepted(answer: Value) -> Result<Value, Halt> {
    let refusal = match &answer {
        Value::String(text) => match text.as_str() {
            "error:notconnected" => Refusal::Detached,
            "error:notvisible" => Refusal::NotVisible,
            "error:notinviewport" => Refusal::NotInViewport,
            "error:optionsnotfound" => Refusal::OptionsNotFound,
            "error:optionnotenabled" => Refusal::OptionNotEnabled,
            _ => return Ok(answer),
        },
        Value::Object(fields) => {
            let text = |name: &str| {
                let text = fields.get(name).and_then(Value::as_str);
                text.map(str::to_owned)
            };
            if let Some(by) = text("hitTargetDescription") {
                Refusal::Covered(by)
            } else if let Some(state) = text("missingState") {
                Refusal::Missing(state)
            } else {
                return Ok(answer);
            }
        }
        _ => return Ok(answer),
    };
    Err(refusal.into())
}

/// The tries of one action on one element.
struct Attempts<'a> {
    page: &'a Page,
    progress: &'a Progress,
    action: &'static str,
    checks: bool,
    done: usize,
}

const WAITS: [u64; 5] = [0, 20, 100, 100, 500];

impl Attempts<'_> {
    async fn begin(&mut self) -> Result<usize, PageError> {
        let action = self.action;
        if let Some(before) = self.done.checked_sub(1) {
            self.progress.log(format!("retrying {action} action"));
            let wait = WAITS.get(before).copied().unwrap_or(500);
            if wait > 0 {
                self.progress.log(format!("  waiting {wait}ms"));
            }
            tokio::time::sleep(std::time::Duration::from_millis(wait.max(1))).await;
        } else {
            self.progress.log(format!("attempting {action} action"));
        }
        if self.checks {
            self.page.settled(self.progress).await?;
        }
        let attempt = self.done;
        self.done += 1;
        Ok(attempt)
    }

    /// Notes why, or gives up on an element that is gone.
    fn refused(&self, halt: Halt) -> Result<(), Halt> {
        let line = match halt {
            Halt::Failed(_) | Halt::Refused(Refusal::Detached) => return Err(halt),
            Halt::Refused(Refusal::NotVisible) => "  element is not visible".to_owned(),
            Halt::Refused(Refusal::NotInViewport) => {
                "  element is outside of the viewport".to_owned()
            }
            Halt::Refused(Refusal::OptionsNotFound) => "  did not find some options".to_owned(),
            Halt::Refused(Refusal::OptionNotEnabled) => {
                "  option being selected is not enabled".to_owned()
            }
            Halt::Refused(Refusal::Covered(by)) => format!("  {by} intercepts pointer events"),
            Halt::Refused(Refusal::Missing(state)) => format!("  element is not {state}"),
        };
        self.progress.log(line);
        Ok(())
    }
}

/// Looks for an element again and again, until an action on it went through.
struct Search<'a> {
    page: &'a Page,
    selector: &'a Selector,
    progress: &'a Progress,
    pauses: Pauses,
    first: bool,
    checks: bool,
    needs_visible_frame: bool,
}

impl<'a> Search<'a> {
    fn new(page: &'a Page, selector: &'a Selector, progress: &'a Progress) -> Self {
        progress.log(format!("waiting for {}", selector.locator));
        Self {
            page,
            selector,
            progress,
            pauses: Pauses::new(progress),
            first: true,
            checks: true,
            needs_visible_frame: true,
        }
    }

    async fn next(&mut self) -> Result<Found, PageError> {
        loop {
            if !std::mem::take(&mut self.first) {
                self.pauses.next().await;
            }
            if self.checks {
                self.page.settled(self.progress).await?;
            }
            match self.page.find(self.selector, true, self.progress).await {
                Ok(Some(found)) if self.needs_visible_frame && !found.frame_visible => {
                    self.progress
                        .log("  element is inside a hidden frame, retrying");
                }
                Ok(Some(found)) => return Ok(found),
                Err(error) if !error.may_retry() => return Err(error),
                Ok(None) | Err(_) => {}
            }
        }
    }

    fn halted(&self, halt: Halt) -> Result<(), PageError> {
        match halt {
            Halt::Failed(error) => Err(error),
            Halt::Refused(_) => {
                self.progress
                    .log("element was detached from the DOM, retrying");
                Ok(())
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Pointer {
    Hover,
    Click { button: Button, clicks: u32 },
    Press,
    Release { steps: u32 },
}

impl Pointer {
    fn name(self) -> &'static str {
        match self {
            Self::Hover => "hover",
            Self::Click { clicks: 2, .. } => "dblclick",
            Self::Click { .. } => "click",
            Self::Press => "move and down",
            Self::Release { .. } => "move and up",
        }
    }

    /// The event the injected script watches.
    fn watched(self) -> &'static str {
        match self {
            Self::Hover => "hover",
            Self::Release { .. } => "drag",
            Self::Click { .. } | Self::Press => "mouse",
        }
    }
}

/// Watches in the page whether the pointer reaches the element it is meant for.
struct Watch<'a> {
    element: &'a Element,
    handle: Handle,
    stopped: bool,
}

impl Watch<'_> {
    async fn stop(&mut self, page: &Page) -> Result<(), Halt> {
        self.stopped = true;
        let bridge = &self.element.bridge;
        let answer = page
            .unless_stalled(
                self.element.frame(),
                bridge.method::<Value>(self.handle.id(), "stop"),
            )
            .await;
        match answer {
            Ok(answer) => accepted(answer).map(drop),
            // The click led away from the page.
            Err(_) => Ok(()),
        }
    }
}

impl Drop for Watch<'_> {
    fn drop(&mut self) {
        if !self.stopped {
            self.element.session().post(
                "Runtime.callFunctionOn",
                json!({
                    "functionDeclaration": "function() { this.stop(); }",
                    "objectId": self.handle.id(),
                }),
            );
        }
    }
}

fn area(quad: &[Point; 4]) -> f64 {
    let mut area = 0.0;
    let next = quad.iter().cycle().skip(1);
    for (one, two) in quad.iter().zip(next) {
        area += (one.x * two.y - two.x * one.y) / 2.0;
    }
    area.abs()
}

fn middle(quad: &[Point; 4]) -> Point {
    Point {
        x: quad.iter().map(|point| point.x / 4.0).sum(),
        y: quad.iter().map(|point| point.y / 4.0).sum(),
    }
}

fn corners(quad: [f64; 8], by: Point) -> [Point; 4] {
    let [x1, y1, x2, y2, x3, y3, x4, y4] = quad;
    [(x1, y1), (x2, y2), (x3, y3), (x4, y4)].map(|(x, y)| Point {
        x: x + by.x,
        y: y + by.y,
    })
}

fn around(quad: [Point; 4]) -> Rect {
    let (mut left, mut top) = (f64::INFINITY, f64::INFINITY);
    let (mut right, mut bottom) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for point in quad {
        left = left.min(point.x);
        top = top.min(point.y);
        right = right.max(point.x);
        bottom = bottom.max(point.y);
    }
    Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

#[derive(Deserialize)]
struct BoxModel {
    model: Boxes,
}

#[derive(Deserialize)]
struct Boxes {
    border: [f64; 8],
    content: [f64; 8],
}

#[derive(Deserialize)]
struct ViewportSize {
    width: f64,
    height: f64,
}

impl Page {
    /// Waits for a navigation of the page that is under way.
    async fn settled(&self, progress: &Progress) -> Result<(), PageError> {
        let (since, url) = {
            let model = self.model();
            let Some(pending) = &model.main().pending else {
                return Ok(());
            };
            let request = pending.request.as_ref();
            let url = request.and_then(|id| Some(model.requests.get(id)?.url.clone()));
            (model.navigations, url)
        };
        let to = url.map(|url| format!(" \"{url}\"")).unwrap_or_default();
        progress.log(format!("  waiting for{to} navigation to finish..."));
        let url = self
            .until(|model| {
                let main = model.main();
                (main.pending.is_none() || model.navigations != since).then(|| main.url.clone())
            })
            .await?;
        progress.log(format!("  navigated to \"{url}\""));
        Ok(())
    }

    /// Where the process of the frame begins to draw, in the page.
    async fn frame_origin(&self, frame: FrameKey) -> Result<Point, PageError> {
        let mut origin = Point { x: 0.0, y: 0.0 };
        let mut frame = frame;
        loop {
            let root = {
                let model = self.model();
                let id = model.target_of(frame).map(|(id, _)| id.clone());
                id.and_then(|id| model.frame_of(&id)).ok_or_else(|| {
                    PageError::Other("Frame has been detached.".to_owned())
                })?
            };
            if root == MAIN {
                return Ok(origin);
            }
            let owner = self.frame_element(root).await?;
            let boxes: BoxModel = owner
                .session()
                .call("DOM.getBoxModel", json!({ "objectId": owner.object() }))
                .await?;
            let content = around(corners(boxes.model.content, origin));
            origin = Point {
                x: content.x,
                y: content.y,
            };
            frame = owner.frame();
        }
    }

    /// Where the element is, or nothing when it is not drawn.
    ///
    /// # Errors
    /// When the page is gone.
    pub async fn bounding_box(&self, element: &Element) -> Result<Option<Rect>, PageError> {
        let boxes = element
            .session()
            .call::<BoxModel>("DOM.getBoxModel", json!({ "objectId": element.object() }))
            .await;
        let boxes = match boxes {
            Ok(boxes) => boxes,
            Err(error) if error.is_closed() => return Err(error.into()),
            Err(_) => return Ok(None),
        };
        match self.frame_origin(element.frame()).await {
            Ok(origin) => Ok(Some(around(corners(boxes.model.border, origin)))),
            Err(error) if error.may_retry() => Ok(None),
            Err(error) => Err(error),
        }
    }

    async fn scroll_if_needed(&self, element: &Element) -> Result<(), Halt> {
        let scrolled = element
            .session()
            .call::<Ignored>(
                "DOM.scrollIntoViewIfNeeded",
                json!({ "objectId": element.object() }),
            )
            .await;
        match scrolled {
            Err(CdpError::Refused { message, .. })
                if message.contains("Node does not have a layout object") =>
            {
                Err(Refusal::NotVisible.into())
            }
            scrolled => Ok(scrolled.map(drop)?),
        }
    }

    async fn clickable_point(&self, element: &Element) -> Result<Point, Halt> {
        #[derive(Deserialize)]
        struct Quads {
            quads: Vec<[f64; 8]>,
        }
        let quads = element
            .session()
            .call::<Quads>("DOM.getContentQuads", json!({ "objectId": element.object() }))
            .await;
        let quads = match quads {
            Ok(Quads { quads }) if !quads.is_empty() => quads,
            Err(error) if error.is_closed() => return Err(error.into()),
            _ => return Err(Refusal::NotVisible.into()),
        };
        let origin = self.frame_origin(element.frame()).await?;
        let viewport: ViewportSize = self.main_bridge().await?.value("viewport", vec![]).await?;
        quads
            .into_iter()
            .map(|quad| {
                corners(quad, origin).map(|point| Point {
                    x: point.x.max(0.0).min(viewport.width),
                    y: point.y.max(0.0).min(viewport.height),
                })
            })
            .find(|quad| area(quad) > 0.99)
            .map(|quad| middle(&quad))
            .ok_or_else(|| Refusal::NotInViewport.into())
    }

    /// Whether nothing covers the frames around the element. Returns the point inside its frame,
    /// or nothing when a frame is turned or scaled.
    async fn point_in_frame(
        &self,
        element: &Element,
        point: Point,
    ) -> Result<Option<Point>, Halt> {
        let mut around = Vec::new();
        let mut frame = element.frame();
        while frame != MAIN {
            let owner = self.frame_element(frame).await?;
            let outside = self
                .bounding_box(&owner)
                .await?
                .ok_or(Refusal::Detached)?;
            let style: Value = owner
                .bridge
                .value("frameStyle", vec![(&owner).into()])
                .await?;
            if style == "transformed" {
                return Ok(None);
            }
            let style = accepted(style)?;
            let edge = |name: &str| style.get(name).and_then(Value::as_f64).unwrap_or_default();
            let inside = Point {
                x: point.x - outside.x - edge("left"),
                y: point.y - outside.y - edge("top"),
            };
            frame = owner.frame();
            around.push((owner, inside));
        }
        // From the page inwards, each frame's element must be what the pointer reaches.
        let mut at = point;
        for (owner, inside) in around.iter().rev() {
            let hit: Value = owner
                .bridge
                .value(
                    "hits",
                    vec![owner.into(), json!({ "x": at.x, "y": at.y }).into()],
                )
                .await?;
            accepted(hit)?;
            at = *inside;
        }
        Ok(Some(at))
    }

    async fn watch<'a>(
        &self,
        element: &'a Element,
        pointer: Pointer,
        point: Point,
    ) -> Result<Watch<'a>, Halt> {
        let inside = self.point_in_frame(element, point).await?;
        let inside = inside.map_or(Value::Null, |point| json!({ "x": point.x, "y": point.y }));
        let bridge = &element.bridge;
        let handle = bridge
            .handle(
                "intercept",
                vec![
                    element.into(),
                    pointer.watched().into(),
                    inside.into(),
                    false.into(),
                ],
            )
            .await?
            .ok_or(Refusal::Detached)?;
        let failed: Option<String> = bridge.method(handle.id(), "refusal").await?;
        match failed {
            None => Ok(Watch {
                element,
                handle,
                stopped: false,
            }),
            Some(failed) if failed == "error:notconnected" => Err(Refusal::Detached.into()),
            Some(by) => Err(Refusal::Covered(by).into()),
        }
    }

    async fn point_once(
        &self,
        progress: &Progress,
        element: &Element,
        pointer: Pointer,
        attempt: usize,
        frame_visible: bool,
    ) -> Result<(), Halt> {
        // Pages with fixed headers may need the element at another edge.
        let edge = [None, Some("end"), Some("center"), Some("start")]
            .get(attempt % 4)
            .copied()
            .flatten();
        let scroll = async || match edge {
            None => self.scroll_if_needed(element).await,
            Some(edge) => {
                let options = json!({ "block": edge, "inline": edge });
                let scrolled: Value = element
                    .bridge
                    .value("scrollIntoView", vec![element.into(), options.into()])
                    .await?;
                accepted(scrolled).map(drop)
            }
        };
        if element.frame() != MAIN {
            // A frame out of sight may not draw, and its elements would never be still.
            let _ = scroll().await;
        }
        let (states, named) = match pointer {
            Pointer::Click { .. } => (
                json!(["visible", "enabled", "stable"]),
                "visible, enabled and stable",
            ),
            _ => (json!(["visible", "stable"]), "visible and stable"),
        };
        progress.log(format!("  waiting for element to be {named}"));
        let answer: Value = element
            .bridge
            .value(
                "states",
                vec![element.into(), states.into(), frame_visible.into()],
            )
            .await?;
        accepted(answer)?;
        progress.log(format!("  element is {named}"));
        progress.log("  scrolling into view if needed");
        scroll().await?;
        progress.log("  done scrolling");
        let point = self.clickable_point(element).await?;
        let point = Point {
            x: (point.x * 100.0).trunc() / 100.0,
            y: (point.y * 100.0).trunc() / 100.0,
        };
        let mut watch = self.watch(element, pointer, point).await?;
        let name = pointer.name();
        let perform = async {
            progress.log(format!("  performing {name} action"));
            let mouse = self.mouse();
            match pointer {
                Pointer::Hover => mouse.move_to(point.x, point.y, 1).await?,
                Pointer::Click { button, clicks } => {
                    mouse.click(point.x, point.y, button, clicks).await?;
                }
                Pointer::Press => {
                    mouse.move_to(point.x, point.y, 1).await?;
                    mouse.down().await?;
                }
                Pointer::Release { steps } => {
                    mouse.move_to(point.x, point.y, steps).await?;
                    mouse.up().await?;
                }
            }
            watch.stop(self).await?;
            progress.log(format!("  {name} action done"));
            Ok::<(), Halt>(())
        };
        if matches!(pointer, Pointer::Click { clicks, .. } if clicks != 2) {
            self.with_navigations(progress, perform).await
        } else {
            perform.await
        }
    }

    async fn point(
        &self,
        progress: &Progress,
        element: &Element,
        pointer: Pointer,
        frame_visible: bool,
    ) -> Result<(), Halt> {
        let mut attempts = Attempts {
            page: self,
            progress,
            action: pointer.name(),
            checks: !matches!(pointer, Pointer::Release { .. }),
            done: 0,
        };
        loop {
            let attempt = attempts.begin().await?;
            match self
                .point_once(progress, element, pointer, attempt, frame_visible)
                .await
            {
                Ok(()) => return Ok(()),
                Err(halt) => attempts.refused(halt)?,
            }
        }
    }

    async fn point_at(
        &self,
        selector: &Selector,
        progress: &Progress,
        pointer: Pointer,
    ) -> Result<(), PageError> {
        let mut search = Search::new(self, selector, progress);
        search.checks = !matches!(pointer, Pointer::Release { .. });
        loop {
            let found = search.next().await?;
            match self
                .point(progress, &found.element, pointer, found.frame_visible)
                .await
            {
                Ok(()) => return Ok(()),
                Err(halt) => search.halted(halt)?,
            }
        }
    }

    /// # Errors
    /// When the element cannot be clicked in time; the log says why.
    pub async fn click(
        &self,
        selector: &Selector,
        button: Button,
        clicks: u32,
        progress: &Progress,
    ) -> Result<(), PageError> {
        self.point_at(selector, progress, Pointer::Click { button, clicks })
            .await
    }

    /// # Errors
    /// When the pointer cannot reach the element in time.
    pub async fn hover(&self, selector: &Selector, progress: &Progress) -> Result<(), PageError> {
        self.point_at(selector, progress, Pointer::Hover).await
    }

    /// # Errors
    /// When one of the two cannot be reached in time.
    pub async fn drag(
        &self,
        source: &Selector,
        target: &Selector,
        steps: u32,
        progress: &Progress,
    ) -> Result<(), PageError> {
        self.point_at(source, progress, Pointer::Press).await?;
        self.point_at(target, progress, Pointer::Release { steps })
            .await
    }

    /// Chooses options of a `select` and returns their values.
    ///
    /// # Errors
    /// When the element is no `select`, or an option does not appear in time.
    pub async fn select(
        &self,
        selector: &Selector,
        options: &Value,
        progress: &Progress,
    ) -> Result<Vec<String>, PageError> {
        let mut search = Search::new(self, selector, progress);
        loop {
            let found = search.next().await?;
            match self.select_on(&found, options, progress).await {
                Ok(chosen) => return Ok(chosen),
                Err(halt) => search.halted(halt)?,
            }
        }
    }

    async fn select_on(
        &self,
        found: &Found,
        options: &Value,
        progress: &Progress,
    ) -> Result<Vec<String>, Halt> {
        let element = &found.element;
        let mut attempts = Attempts {
            page: self,
            progress,
            action: "select option",
            checks: true,
            done: 0,
        };
        loop {
            attempts.begin().await?;
            progress.log("  waiting for element to be visible and enabled");
            let answer: Result<Value, PageError> = element
                .bridge
                .value(
                    "select",
                    vec![
                        element.into(),
                        options.clone().into(),
                        found.frame_visible.into(),
                    ],
                )
                .await;
            match answer.map_err(Halt::from).and_then(accepted) {
                Ok(chosen) => {
                    progress.log("  selected specified option(s)");
                    return serde_json::from_value(chosen)
                        .map_err(|error| PageError::Script(error.to_string()).into());
                }
                Err(halt) => attempts.refused(halt)?,
            }
        }
    }

    /// Puts files into a file input.
    ///
    /// # Errors
    /// When the element is no file input, or takes only one file.
    pub async fn set_files(
        &self,
        selector: &Selector,
        files: &[String],
        progress: &Progress,
    ) -> Result<(), PageError> {
        let mut search = Search::new(self, selector, progress);
        search.needs_visible_frame = false;
        loop {
            let found = search.next().await?;
            match self.set_files_on(&found.element, files).await {
                Ok(()) => return Ok(()),
                Err(halt) => search.halted(halt)?,
            }
        }
    }

    async fn set_files_on(&self, element: &Element, files: &[String]) -> Result<(), Halt> {
        let input = element
            .bridge
            .element("fileInput", vec![element.into(), (files.len() > 1).into()])
            .await?
            .ok_or(Refusal::Detached)?;
        input
            .session()
            .call::<Ignored>(
                "DOM.setFileInputFiles",
                json!({ "objectId": input.object(), "files": files }),
            )
            .await?;
        Ok(())
    }

    /// Scrolls to an element once it is still.
    ///
    /// # Errors
    /// When it is not there in time, or goes away meanwhile.
    pub async fn scroll_into_view(
        &self,
        selector: &Selector,
        progress: &Progress,
    ) -> Result<Element, PageError> {
        let element = self.attached(selector, progress).await?;
        let mut attempts = Attempts {
            page: self,
            progress,
            action: "scroll into view",
            checks: true,
            done: 0,
        };
        loop {
            attempts.begin().await?;
            progress.log("  waiting for element to be stable");
            let scrolled = async {
                let answer: Value = element
                    .bridge
                    .value(
                        "states",
                        vec![(&element).into(), json!(["stable"]).into(), true.into()],
                    )
                    .await?;
                accepted(answer)?;
                self.scroll_if_needed(&element).await
            };
            match scrolled.await {
                Ok(()) => return Ok(element),
                Err(halt) => attempts.refused(halt).map_err(Halt::fixed)?,
            }
        }
    }

    /// # Errors
    /// When the element is gone.
    pub async fn focus(&self, element: &Element, reset_selection: bool) -> Result<(), PageError> {
        let focused = async {
            let answer: Value = element
                .bridge
                .value("focus", vec![element.into(), reset_selection.into()])
                .await?;
            accepted(answer).map(drop)
        };
        focused.await.map_err(Halt::fixed)
    }

    /// Replaces the text of a field.
    ///
    /// # Errors
    /// When the element is gone, or cannot be filled in time.
    pub async fn fill(
        &self,
        element: &Element,
        text: &str,
        progress: &Progress,
    ) -> Result<(), PageError> {
        progress.log(format!("  fill(\"{text}\")"));
        let mut attempts = Attempts {
            page: self,
            progress,
            action: "fill",
            checks: true,
            done: 0,
        };
        loop {
            attempts.begin().await?;
            progress.log("  waiting for element to be visible, enabled and editable");
            let answer: Result<Value, PageError> = element
                .bridge
                .value("fill", vec![element.into(), text.into(), true.into()])
                .await;
            match answer.map_err(Halt::from).and_then(accepted) {
                Ok(answer) if answer == "needsinput" => {
                    return if text.is_empty() {
                        self.keyboard().press("Delete").await
                    } else {
                        self.keyboard().insert(text).await
                    };
                }
                Ok(_) => return Ok(()),
                Err(halt) => attempts.refused(halt).map_err(Halt::fixed)?,
            }
        }
    }
}
