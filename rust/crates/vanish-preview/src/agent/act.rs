//! What an agent does with a page's elements. One deadline covers all steps of an action.

use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::future::join_all;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;
use vanish_contracts::{
    PreviewAutomationActInputButton, PreviewAutomationClickInput, PreviewAutomationDragInput,
    PreviewAutomationEvaluateInput, PreviewAutomationHoverInput, PreviewAutomationPressInput,
    PreviewAutomationPressInputKey, PreviewAutomationScrollInput, PreviewAutomationSelectInput,
    PreviewAutomationSelectResult, PreviewAutomationTypeInput, PreviewAutomationUploadInput,
    PreviewAutomationWaitForInput,
};
use vanish_preview_wire::stream::{FromServer, Pointer, PointerPhase};

use crate::error::{OperationError, with_last_state};
use crate::page::{
    Argument, Button, Element, FrameKey, Handle, MAIN, Page, PageError, Point, Progress, Rect,
    Selector, World,
};
use crate::recording::GLIDE;
use crate::tabs::Tab;
use crate::text::{first_line, prefix};
use crate::viewer::next_mark;

const TYPING: &str = include_str!("typing.js");
const CURSOR_MOVE: Duration = Duration::from_millis(160);
const CLICK_LEAD: Duration = Duration::from_millis(40);
const COUNT_TIMEOUT: Duration = Duration::from_millis(250);
/// A frame that does not answer at once is not where the agent is typing; it must not hold the
/// key back for the whole deadline.
const FOCUS_PROBE: Duration = Duration::from_millis(500);
const WAIT_POLL: Duration = Duration::from_millis(100);
const MAX_EVALUATION_BYTES: usize = 64_000;
const MAX_TARGET: usize = 200;
const DETACHED: &str = "locator.scrollIntoViewIfNeeded: Element is not attached to the DOM";

/// An action in a tab, with the time it has.
pub(super) struct Acting<'a> {
    pub(super) tab: &'a Arc<Tab>,
    pub(super) deadline: Instant,
    pub(super) timeout: Duration,
}

/// The locator an agent named, in either field.
fn named<'a>(locator: Option<&'a String>, selector: Option<&'a String>) -> Option<&'a str> {
    locator.or(selector).map(String::as_str)
}

fn center(rect: Rect) -> Point {
    Point {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    }
}

/// The names of the last snapshot stand for Playwright's own, which any later one gives out again.
fn native_selector(tab: &Tab, text: &str) -> Result<String, OperationError> {
    #[allow(clippy::unwrap_used)]
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r#"\\.|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#,
            r"|`(?:\\.|[^`\\])*`"
        ))
        .unwrap()
    });
    #[allow(clippy::unwrap_used)]
    static ENGINE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:^|>>)\s*\*?aria-ref\s*=").unwrap());
    #[allow(clippy::unwrap_used)]
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*aria-ref\s*=\s*(\S+)\s*$").unwrap());
    if !ENGINE.is_match(&QUOTED.replace_all(text, " ")) {
        return Ok(text.to_owned());
    }
    let native = NAME
        .captures(text)
        .and_then(|found| found.get(1))
        .and_then(|name| tab.state().refs.names.get(name.as_str()).cloned());
    native
        .map(|native| format!("aria-ref={native}"))
        .ok_or_else(|| OperationError::Selector {
            message: "This element ref is stale or belongs to another tab. Take a fresh snapshot and use its locator.".to_owned(),
            stale: true,
        })
}

/// A failed step, still with Playwright's log.
enum Failure {
    Page(PageError),
    Operation(OperationError),
}

impl From<PageError> for Failure {
    fn from(error: PageError) -> Self {
        Self::Page(error)
    }
}

impl From<OperationError> for Failure {
    fn from(error: OperationError) -> Self {
        Self::Operation(error)
    }
}

impl From<Failure> for OperationError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Page(error) => error.into(),
            Failure::Operation(error) => error,
        }
    }
}

impl Tab {
    /// Shows where the agent points, to everyone who looks and in a recording, before it acts.
    async fn point(&self, Point { x, y }: Point, click: bool) {
        let recording = self.state().recording.clone();
        let looks = self.viewers().iter().any(|viewer| !viewer.is_paused());
        if !looks && recording.is_none() {
            return;
        }
        let show = |phase| {
            let mark = FromServer::Pointer(Pointer {
                phase,
                x,
                y,
                sequence: next_mark(),
            });
            for viewer in self.viewers() {
                if !viewer.is_paused() {
                    viewer.push(mark.clone());
                }
            }
        };
        show(PointerPhase::Move);
        match &recording {
            // The action waits for the end of the movement, so that the video and the page agree.
            // A recorder that hangs never answers, so the wait for its start has an end.
            Some(recording) => {
                let started = recording.cursor(x, y, false);
                let _ = tokio::time::timeout(GLIDE, started).await;
                tokio::time::sleep(GLIDE).await;
            }
            None => tokio::time::sleep(CURSOR_MOVE).await,
        }
        if !click {
            return;
        }
        show(PointerPhase::Click);
        if let Some(recording) = &recording {
            drop(recording.cursor(x, y, true));
        }
        tokio::time::sleep(CLICK_LEAD).await;
    }
}

impl Acting<'_> {
    fn page(&self) -> &Page {
        &self.tab.page
    }

    fn left(&self) -> Duration {
        self.deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1))
    }

    /// Reads a selector for the first step of an action, which a wrong one is told by.
    async fn selector(&self, action: &'static str, text: &str) -> Result<Selector, Failure> {
        let native = native_selector(self.tab, text)?;
        let progress = Progress::new(action, self.left());
        let read = async {
            loop {
                match self.page().selector(&native).await {
                    // Its document went away; the next one reads it.
                    Err(error) if error.may_retry() => {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    read => return read,
                }
            }
        };
        Ok(progress.run(read).await?)
    }

    /// Scrolls to an element, again when the page replaces it meanwhile.
    async fn scroll_to(&self, selector: &Selector) -> Result<Element, PageError> {
        loop {
            let progress = Progress::new("locator.scrollIntoViewIfNeeded", self.left());
            let scrolled = progress
                .run(self.page().scroll_into_view(selector, &progress))
                .await;
            match scrolled {
                Err(error)
                    if first_line(&error.to_string()) == DETACHED
                        && Instant::now() < self.deadline => {}
                scrolled => return scrolled,
            }
        }
    }

    async fn target_point(&self, selector: &Selector) -> Result<Point, PageError> {
        let element = self.scroll_to(selector).await?;
        let progress = Progress::new("locator.boundingBox", self.left());
        let rect = progress.run(self.page().bounding_box(&element)).await?;
        Ok(rect.map_or_else(
            || {
                let size = self.page().viewport();
                Point {
                    x: f64::from(size.width) / 2.0,
                    y: f64::from(size.height) / 2.0,
                }
            },
            center,
        ))
    }

    /// Clicks, or answers when a dialog opens: the click itself ends only with the dialog.
    pub(super) async fn click(
        &self,
        input: &PreviewAutomationClickInput,
    ) -> Result<(), OperationError> {
        let text = named(input.locator.as_ref(), input.selector.as_ref());
        let selector = match text {
            Some(text) => Some(
                self.selector("locator.scrollIntoViewIfNeeded", text)
                    .await?,
            ),
            None => None,
        };
        match (
            self.click_at(selector.as_ref(), input).await,
            selector,
            text,
        ) {
            (Err(PageError::Timeout { log, .. }), Some(selector), Some(text)) => {
                Err(self.click_timed_out(&selector, text, &log).await)
            }
            (Err(PageError::Timeout { .. }), ..) => Err(OperationError::late(
                "The page did not answer. The click may have happened; check the page before retrying.",
                None,
            )),
            (clicked, ..) => Ok(clicked?),
        }
    }

    async fn click_at(
        &self,
        selector: Option<&Selector>,
        input: &PreviewAutomationClickInput,
    ) -> Result<(), PageError> {
        let point = match selector {
            Some(selector) => self.target_point(selector).await?,
            None => Point {
                x: input.x.unwrap_or(0.0),
                y: input.y.unwrap_or(0.0),
            },
        };
        self.tab.point(point, true).await;
        let button = match input.button {
            Some(PreviewAutomationActInputButton::Right) => Button::Right,
            Some(PreviewAutomationActInputButton::Middle) => Button::Middle,
            _ => Button::Left,
        };
        let clicks = input
            .click_count
            .and_then(|count| u32::try_from(count).ok())
            .unwrap_or(1);
        let dialog = self.tab.next_dialog();
        let page = self.page().clone();
        let selector = selector.cloned();
        let left = self.left();
        // On its own, so that it goes on when a dialog answers first.
        let clicked = tokio::spawn(async move {
            let Some(selector) = selector else {
                return Progress::new("mouse.click", left)
                    .run(page.mouse().click(point.x, point.y, button, clicks))
                    .await;
            };
            let progress = Progress::new("locator.click", left);
            progress
                .run(page.click(&selector, button, clicks, &progress))
                .await
        });
        tokio::select! {
            clicked = clicked => clicked.unwrap_or_else(|_| Err(PageError::closed())),
            () = dialog => Ok(()),
        }
    }

    /// Playwright's timeout names neither the target nor why it waited. Counting only after the wait
    /// failed keeps the wait as it is, but the count describes the page after the timeout, not what
    /// the click did: the click can be done already while the navigation it started is waited for.
    async fn click_timed_out(
        &self,
        selector: &Selector,
        text: &str,
        log: &[String],
    ) -> OperationError {
        let quoted = Value::from(text).to_string();
        // The warning leads and the target is cut, so that a short reply still has the warning.
        let short = prefix(&quoted, MAX_TARGET);
        let target = if short.len() < quoted.len() {
            format!("{short}...")
        } else {
            quoted
        };
        let count = tokio::time::timeout(COUNT_TIMEOUT, self.page().count(selector)).await;
        let reason = match count {
            Ok(Ok(0)) => format!(
                "The click may have happened and removed its target or navigated; check the page before retrying. No element matches {target} after the timeout; take a fresh snapshot and use its locator."
            ),
            Ok(Ok(_)) => format!(
                "The click may have happened; check the page before retrying. {target} still matches an element after the timeout."
            ),
            _ => format!(
                "The click may have happened; check the page before retrying. Whether {target} still matches an element is unknown."
            ),
        };
        OperationError::late(with_last_state(&reason, log), None)
    }

    pub(super) async fn hover(
        &self,
        input: &PreviewAutomationHoverInput,
    ) -> Result<(), OperationError> {
        let Some(text) = named(input.locator.as_ref(), input.selector.as_ref()) else {
            let (x, y) = (input.x.unwrap_or(0.0), input.y.unwrap_or(0.0));
            self.tab.point(Point { x, y }, false).await;
            let progress = Progress::new("mouse.move", self.left());
            return Ok(progress.run(self.page().mouse().move_to(x, y, 1)).await?);
        };
        let selector = self
            .selector("locator.scrollIntoViewIfNeeded", text)
            .await?;
        let point = self.target_point(&selector).await?;
        self.tab.point(point, false).await;
        let progress = Progress::new("locator.hover", self.left());
        progress
            .run(self.page().hover(&selector, &progress))
            .await?;
        Ok(())
    }

    /// Finds the element and calls a function of ours with it.
    async fn on_element<T: serde::de::DeserializeOwned>(
        &self,
        text: &str,
        function: &str,
        arguments: impl for<'e> Fn(&'e Element) -> Vec<Argument<'e>>,
    ) -> Result<(Selector, T), OperationError> {
        let selector = self.selector("locator.evaluate", text).await?;
        let progress = Progress::new("locator.evaluate", self.left());
        let answer = progress
            .run(async {
                let element = self.page().attached(&selector, &progress).await?;
                let context = Arc::clone(&element.bridge.context);
                context.call(function, arguments(&element)).await
            })
            .await?;
        Ok((selector, answer))
    }

    pub(super) async fn select(
        &self,
        input: &PreviewAutomationSelectInput,
    ) -> Result<PreviewAutomationSelectResult, OperationError> {
        #[derive(Deserialize)]
        struct Choice {
            value: String,
            label: String,
        }
        const OPTIONS: &str = "element => element.tagName === 'SELECT' ? Array.from(element.options, ({ value, label }) => ({ value, label })) : null";
        let text = named(input.locator.as_ref(), input.selector.as_ref()).unwrap_or_default();
        let (selector, options): (_, Option<Vec<Choice>>) = self
            .on_element(text, OPTIONS, |element| vec![element.into()])
            .await?;
        let Some(options) = options else {
            return Err(OperationError::NotEditable(
                "This element is not a <select>. Click a custom dropdown, then click its option."
                    .to_owned(),
            ));
        };
        // A label passes with its value: options can share a value, and Playwright compares labels
        // without regard to their spaces, so that either alone can choose an earlier option.
        let choices: Vec<Option<Value>> = input
            .values
            .iter()
            .map(|entry| {
                if options.iter().any(|option| option.value == *entry) {
                    return Some(json!({ "value": entry }));
                }
                options
                    .iter()
                    .find(|option| option.label == *entry)
                    .or_else(|| {
                        options
                            .iter()
                            .find(|option| option.label.trim() == entry.trim())
                    })
                    .map(|option| json!({ "value": option.value, "label": option.label }))
            })
            .collect();
        // An option that is not there yet is waited for by its value or label.
        let wanted: Vec<Value> = if choices.iter().all(Option::is_some) {
            choices.into_iter().flatten().collect()
        } else {
            choices
                .iter()
                .zip(&input.values)
                .map(|(choice, entry)| {
                    let value = choice
                        .as_ref()
                        .and_then(|choice| choice.get("value"))
                        .and_then(Value::as_str)
                        .unwrap_or(entry);
                    json!({ "valueOrLabel": value })
                })
                .collect()
        };
        let progress = Progress::new("locator.selectOption", self.left());
        let selected = progress
            .run(
                self.page()
                    .select(&selector, &Value::from(wanted), &progress),
            )
            .await?;
        Ok(PreviewAutomationSelectResult { selected })
    }

    pub(super) async fn drag(
        &self,
        input: &PreviewAutomationDragInput,
    ) -> Result<(), OperationError> {
        let source = self
            .selector("locator.scrollIntoViewIfNeeded", &input.source)
            .await?;
        let target = self.selector("locator.dragTo", &input.target).await?;
        let point = self.target_point(&source).await?;
        self.tab.point(point, false).await;
        let left = self.left();
        let page = self.page().clone();
        let to = target.clone();
        // On its own, so that no call that ends early leaves the button down.
        let dragged = tokio::spawn(async move {
            let progress = Progress::new("locator.dragTo", left);
            // The browser delivers one movement before a drag starts; steps give the page more.
            progress.run(page.drag(&source, &to, 5, &progress)).await
        });
        let progress = Progress::new("locator.boundingBox", self.left());
        let end = progress
            .run(async {
                let element = self.page().attached(&target, &progress).await?;
                self.page().bounding_box(&element).await
            })
            .await;
        if let Ok(Some(rect)) = end {
            self.tab.point(center(rect), false).await;
        }
        dragged.await.unwrap_or_else(|_| Err(PageError::closed()))?;
        Ok(())
    }

    pub(super) async fn upload(
        &self,
        input: &PreviewAutomationUploadInput,
    ) -> Result<(), OperationError> {
        let relative = input
            .paths
            .iter()
            .find(|path| !std::path::Path::new(path).is_absolute());
        if let Some(path) = relative {
            return Err(OperationError::failed(format!(
                "Upload paths must be absolute: {path}"
            )));
        }
        if let Some(text) = named(input.locator.as_ref(), input.selector.as_ref()) {
            let selector = self.selector("locator.setInputFiles", text).await?;
            let progress = Progress::new("locator.setInputFiles", self.left());
            return Ok(progress
                .run(self.page().set_files(&selector, &input.paths, &progress))
                .await?);
        }
        let open = self.tab.state().chooser.as_ref().map(|open| open.chooser);
        let Some(chooser) = open else {
            return Err(OperationError::failed(
                "No file picker is open. Click the page's upload control first, or pass the file input's locator.",
            ));
        };
        if input.paths.len() > 1 && !chooser.multiple {
            return Err(OperationError::failed("This file picker accepts one file."));
        }
        if !input.paths.is_empty() {
            let progress = Progress::new("fileChooser.setFiles", self.left());
            progress
                .run(self.page().choose_files(chooser, &input.paths))
                .await?;
        }
        self.tab.close_chooser(chooser);
        Ok(())
    }

    pub(super) async fn scroll(
        &self,
        input: &PreviewAutomationScrollInput,
    ) -> Result<(), OperationError> {
        let (x, y) = (input.delta_x.unwrap_or(0.0), input.delta_y.unwrap_or(0.0));
        if let Some(text) = named(input.locator.as_ref(), input.selector.as_ref()) {
            let scroll = "(element, x, y) => { element.scrollBy(x, y); return null; }";
            let (_, ()) = self
                .on_element(text, scroll, |element| {
                    vec![element.into(), x.into(), y.into()]
                })
                .await?;
            return Ok(());
        }
        let scrolled = async {
            let world = self.page().world(MAIN, World::Own).await?;
            world
                .call::<()>(
                    "(x, y) => { scrollBy(x, y); return null; }",
                    vec![x.into(), y.into()],
                )
                .await
        };
        self.answer(scrolled, self.left()).await
    }

    // Typing ----------------------------------------------------------------------------------

    /// The page's answer. Finding an element has Playwright's timeout, a page that stops answering
    /// has not.
    async fn answer<T>(
        &self,
        answer: impl Future<Output = Result<T, PageError>>,
        timeout: Duration,
    ) -> Result<T, OperationError> {
        match tokio::time::timeout(timeout, answer).await {
            Ok(answer) => Ok(answer?),
            Err(_) => {
                let ms = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
                Err(OperationError::Timeout {
                    message: format!(
                        "The page did not answer within {ms}ms. Check the field before retrying."
                    ),
                    timeout_ms: Some(ms),
                    reason: None,
                    stages: None,
                })
            }
        }
    }

    async fn typing<T: serde::de::DeserializeOwned>(
        &self,
        frame: FrameKey,
        name: &str,
        arguments: Vec<Argument<'_>>,
    ) -> Result<T, PageError> {
        let world = self.page().world(frame, World::Own).await?;
        world
            .call(&format!("(...all) => {TYPING}.{name}(...all)"), arguments)
            .await
    }

    async fn field(
        &self,
        frame: FrameKey,
        target: Option<&Element>,
        fill: bool,
    ) -> Result<Option<Element>, PageError> {
        let bridge = match target {
            // A selector of the page's own world finds its elements there.
            Some(target) => target.bridge.clone(),
            None => self.page().bridge(frame).await?,
        };
        let target = target.map_or(Argument::Value(Value::Null), Argument::from);
        bridge
            .pick(
                &format!("(target, fill) => {TYPING}.textTarget(target, fill)"),
                vec![target, fill.into()],
            )
            .await
    }

    async fn active_tag(&self, frame: FrameKey) -> Option<String> {
        let tag = self.typing::<Option<String>>(frame, "activeTag", vec![]);
        let tag = tokio::time::timeout(self.left().min(FOCUS_PROBE), tag).await;
        tag.ok()?.ok()?.filter(|tag| tag != "BODY" && tag != "HTML")
    }

    /// The frame inside that has the focus. A parent does not always know: a click into a frame of
    /// another process can focus its editor alone, so the frames are asked.
    async fn focused_frame(&self) -> Option<FrameKey> {
        let page = self.page();
        let frames: Vec<FrameKey> = page
            .frames()
            .into_iter()
            .filter(|frame| *frame != MAIN)
            .collect();
        let tags = join_all(frames.iter().map(|frame| self.active_tag(*frame))).await;
        let focused: Vec<FrameKey> = frames
            .iter()
            .zip(tags)
            .filter(|(_, tag)| tag.is_some())
            .map(|(frame, _)| *frame)
            .collect();
        // The frames around the focused one name its element as theirs.
        focused
            .iter()
            .find(|frame| {
                !focused
                    .iter()
                    .any(|other| page.parent_frame(*other) == Some(**frame))
            })
            .copied()
    }

    /// Focuses the frames around a field from the top, so that keys reach it. That resets the focus
    /// inside, so a frame that has it already is left alone and the rest is restored.
    async fn focus_frames(&self, frame: FrameKey) -> Result<(), OperationError> {
        let page = self.page();
        let mut chain = Vec::new();
        let mut around = Some(frame);
        while let Some(frame) = around.filter(|frame| *frame != MAIN) {
            chain.push(frame);
            around = page.parent_frame(frame);
        }
        let saved = async {
            let world = page.world(frame, World::Own).await?;
            world
                .call_handle(&format!("() => {TYPING}.saveFocus()"), vec![])
                .await
        };
        let saved = self.answer(saved, self.left()).await?;
        let mut moved = false;
        for child in chain.into_iter().rev() {
            let focused = async {
                let element = page.frame_element(child).await?;
                self.typing::<bool>(element.frame(), "focusFrame", vec![(&element).into()])
                    .await
            };
            moved |= self.answer(focused, self.left()).await?;
        }
        if let Some(saved) = saved.filter(|_| moved) {
            let restored = async {
                self.page()
                    .bridge(frame)
                    .await?
                    .method(saved.id(), "restore")
                    .await
            };
            self.answer::<Option<()>>(restored, self.left()).await?;
        }
        Ok(())
    }

    async fn focused_field(&self) -> Result<Option<Element>, OperationError> {
        let field = self
            .answer(self.field(MAIN, None, false), self.left())
            .await?;
        if field.is_some() || self.page().frame_count() == 1 {
            return Ok(field);
        }
        let Some(frame) = self.focused_frame().await else {
            return Ok(None);
        };
        self.focus_frames(frame).await?;
        self.answer(self.field(frame, None, false), self.left())
            .await
    }

    pub(super) async fn type_text(
        &self,
        input: &PreviewAutomationTypeInput,
    ) -> Result<(), OperationError> {
        let clear = input.clear == Some(true);
        let text = named(input.locator.as_ref(), input.selector.as_ref());
        let field = match text {
            None => self.focused_field().await?,
            Some(text) => {
                let selector = self.selector("locator.evaluateHandle", text).await?;
                let progress = Progress::new("locator.evaluateHandle", self.left());
                let field = progress.run(async {
                    let element = self.page().attached(&selector, &progress).await?;
                    self.field(element.frame(), Some(&element), clear).await
                });
                field.await?
            }
        };
        let Some(field) = field else {
            return Err(OperationError::NotEditable(
                "The target is not an enabled text field, so no text was typed.".to_owned(),
            ));
        };
        if text.is_some() && field.frame() != MAIN {
            self.focus_frames(field.frame()).await?;
            if !clear {
                self.answer(self.page().focus(&field, false), self.left())
                    .await?;
            }
        }
        if clear && text.is_some() {
            let value_only =
                self.typing::<bool>(field.frame(), "takesValueOnly", vec![(&field).into()]);
            if self.answer(value_only, self.left()).await? {
                return self.fill(&field, &input.text).await;
            }
        }
        let guard = Guard::set(self, &field).await?;
        let typed = guard.type_text(self, &field, input, text.is_some()).await;
        if let Err(error) = typed {
            // The first error counts, even when the time is over or the page is gone.
            let _ = tokio::time::timeout(Duration::from_millis(100), guard.stop(self)).await;
            return Err(error);
        }
        if self.answer(guard.stop(self), self.left()).await? {
            return Err(guard.lost_focus(input));
        }
        Ok(())
    }

    async fn fill(&self, field: &Element, text: &str) -> Result<(), OperationError> {
        let progress = Progress::new("elementHandle.fill", self.left());
        Ok(progress
            .run(self.page().fill(field, text, &progress))
            .await?)
    }

    pub(super) async fn press(
        &self,
        input: &PreviewAutomationPressInput,
    ) -> Result<(), OperationError> {
        if self.page().frame_count() > 1
            && self.active_tag(MAIN).await.is_none()
            && let Some(frame) = self.focused_frame().await
        {
            self.focus_frames(frame).await?;
        }
        if Instant::now() >= self.deadline {
            return Err(OperationError::late(
                "The page did not say in time where the focus is, so the key was not pressed.",
                None,
            ));
        }
        let key = match &input.key {
            PreviewAutomationPressInputKey::Text(key) => key,
            PreviewAutomationPressInputKey::Member0(_) => " ",
        };
        let mut keys: Vec<&str> = input
            .modifiers
            .iter()
            .flatten()
            .map(|modifier| modifier.as_str())
            .collect();
        keys.push(key);
        let keyboard = self.page().keyboard();
        let pressed = Progress::new("keyboard.press", self.left())
            .run(keyboard.press(&keys.join("+")))
            .await;
        match pressed {
            Err(PageError::Timeout { .. }) => {
                keyboard.let_go().await;
                Err(OperationError::late(
                    "The page did not answer. The key may have been pressed; check the page before retrying.",
                    None,
                ))
            }
            pressed => Ok(pressed?),
        }
    }

    // Reading ---------------------------------------------------------------------------------

    /// Evaluates in the page's own world, as its console does. A script that is too slow is ended,
    /// or it would block the tab for everyone.
    pub(super) async fn evaluate(
        &self,
        input: &PreviewAutomationEvaluateInput,
    ) -> Result<Value, OperationError> {
        let session = self.page().session();
        let params = |repl: bool| {
            let mut params = json!({
                "expression": input.expression,
                "awaitPromise": input.await_promise.unwrap_or(true),
                "returnByValue": true,
            });
            if repl && let Some(params) = params.as_object_mut() {
                params.insert("replMode".to_owned(), true.into());
            }
            params
        };
        let evaluated = async {
            let classic: Evaluated = session.call("Runtime.evaluate", params(false)).await?;
            // The console's mode allows `await` at the top but does not wait for a promise at the
            // end, so it only gets what the page's parser refused, of which nothing ran.
            let unparsed = classic.exception_details.as_ref().is_some_and(|failure| {
                let class = failure
                    .exception
                    .as_ref()
                    .and_then(|thrown| thrown.class_name.as_deref());
                class == Some("SyntaxError")
                    && failure.script_id.is_some()
                    && failure.stack_trace.is_none()
            });
            if unparsed && input.expression.contains("await") {
                session.call("Runtime.evaluate", params(true)).await
            } else {
                Ok(classic)
            }
        };
        let Ok(evaluated) = tokio::time::timeout_at(self.deadline, evaluated).await else {
            session.post("Runtime.terminateExecution", json!({}));
            return Err(OperationError::timeout(format!(
                "Evaluation did not finish within {}ms and was stopped.",
                self.timeout.as_millis()
            )));
        };
        let evaluated = evaluated?;
        if let Some(failure) = evaluated.exception_details {
            let thrown = failure.exception.unwrap_or_default();
            let message = match (thrown.description, thrown.value) {
                (Some(description), _) => description,
                (None, Some(Value::String(value))) => format!("{} {value}", failure.text),
                (None, Some(value)) => format!("{} {value}", failure.text),
                (None, None) => failure.text,
            };
            return Err(OperationError::failed(message));
        }
        let result = evaluated.result;
        let value = result
            .value
            .or(result.description.map(Value::String))
            .unwrap_or(Value::Null);
        let bytes = value.to_string().len();
        if bytes > MAX_EVALUATION_BYTES {
            return Err(OperationError::TooLarge {
                message: format!(
                    "Evaluation result is {bytes} bytes; the limit is {MAX_EVALUATION_BYTES}."
                ),
                maximum: MAX_EVALUATION_BYTES as u64,
            });
        }
        Ok(value)
    }

    /// Waits until every condition holds at once.
    pub(super) async fn wait_for(
        &self,
        input: &PreviewAutomationWaitForInput,
    ) -> Result<(), OperationError> {
        let selector = match named(input.locator.as_ref(), input.selector.as_ref()) {
            Some(text) => Some(self.selector("locator.count", text).await?),
            None => None,
        };
        let holds = async {
            loop {
                let there = async {
                    match &selector {
                        Some(selector) => Ok(self
                            .page()
                            .count(selector)
                            .await
                            .map_err(|error| error.of("locator.count"))?
                            > 0),
                        None => Ok::<_, PageError>(true),
                    }
                };
                let written = async {
                    let Some(text) = &input.text else {
                        return true;
                    };
                    let read = async {
                        let world = self.page().world(MAIN, World::Own).await?;
                        let includes = "text => (document.body?.innerText ?? '').includes(text)";
                        world
                            .call::<bool>(includes, vec![text.as_str().into()])
                            .await
                    };
                    // A navigation can end the document meanwhile, which means not yet.
                    read.await.unwrap_or(false)
                };
                let (there, written) = tokio::join!(there, written);
                let at = input
                    .url_includes
                    .as_ref()
                    .is_none_or(|part| self.page().url().contains(part.as_str()));
                if there? && written && at {
                    return Ok(());
                }
                tokio::time::sleep(WAIT_POLL).await;
            }
        };
        match tokio::time::timeout_at(self.deadline, holds).await {
            Ok(held) => held,
            Err(_) => Err(OperationError::timeout(format!(
                "Waited {}ms without every condition holding.",
                self.timeout.as_millis()
            ))),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Evaluated {
    #[serde(default)]
    result: Remote,
    exception_details: Option<Exception>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Remote {
    class_name: Option<String>,
    /// `null` counts as a value.
    #[serde(default, deserialize_with = "present")]
    value: Option<Value>,
    description: Option<String>,
}

fn present<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(value).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Exception {
    text: String,
    exception: Option<Remote>,
    script_id: Option<String>,
    stack_trace: Option<Value>,
}

/// Keeps keys from reaching anything but their field while text is typed.
struct Guard {
    handle: Handle,
    frame: FrameKey,
    interrupted: Arc<AtomicBool>,
    sent: std::sync::atomic::AtomicUsize,
}

impl Guard {
    async fn set(acting: &Acting<'_>, field: &Element) -> Result<Self, OperationError> {
        let left = acting.left();
        let context = &field.bridge.context;
        let timeout = u64::try_from(left.as_millis()).unwrap_or(u64::MAX);
        let handle = acting
            .answer(
                context.call_handle(
                    &format!("(field, timeout) => {TYPING}.guardTyping(field, timeout)"),
                    vec![field.into(), timeout.into()],
                ),
                left,
            )
            .await?
            .ok_or_else(|| OperationError::failed("The page did not guard its field."))?;
        let interrupted = Arc::new(AtomicBool::new(false));
        let lost = Arc::clone(&interrupted);
        // Answers when the field loses the focus, or when its document is gone.
        context.session.send(
            "Runtime.callFunctionOn",
            json!({
                "objectId": handle.id(),
                "functionDeclaration": "function () { return this.lost(); }",
                "awaitPromise": true,
            }),
            Box::new(move |_| lost.store(true, Ordering::Release)),
        );
        Ok(Self {
            handle,
            frame: field.frame(),
            interrupted,
            sent: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    async fn ask(&self, acting: &Acting<'_>, name: &str) -> Result<bool, PageError> {
        let bridge = acting.page().bridge(self.frame).await?;
        bridge.method(self.handle.id(), name).await
    }

    /// Whether a key was kept from another field.
    async fn stop(&self, acting: &Acting<'_>) -> Result<bool, PageError> {
        self.ask(acting, "stop").await
    }

    fn progress(&self, input: &PreviewAutomationTypeInput) -> String {
        format!(
            "Sent {} of {} UTF-16 code units. Check the field before retrying.",
            self.sent.load(Ordering::Relaxed),
            input.text.encode_utf16().count()
        )
    }

    fn lost_focus(&self, input: &PreviewAutomationTypeInput) -> OperationError {
        OperationError::failed(format!("The target lost focus. {}", self.progress(input)))
    }

    async fn require_focus(
        &self,
        acting: &Acting<'_>,
        input: &PreviewAutomationTypeInput,
    ) -> Result<(), OperationError> {
        self.check_time(acting, input)?;
        if acting
            .answer(self.ask(acting, "ready"), acting.left())
            .await?
        {
            Ok(())
        } else {
            Err(self.lost_focus(input))
        }
    }

    fn check_time(
        &self,
        acting: &Acting<'_>,
        input: &PreviewAutomationTypeInput,
    ) -> Result<(), OperationError> {
        if Instant::now() < acting.deadline {
            return Ok(());
        }
        Err(self.late(acting, input))
    }

    fn late(&self, acting: &Acting<'_>, input: &PreviewAutomationTypeInput) -> OperationError {
        OperationError::late(
            self.progress(input),
            u64::try_from(acting.timeout.as_millis()).ok(),
        )
    }

    /// Waits for keys no longer than the action may take: a page that hangs never takes them.
    async fn sent(
        &self,
        acting: &Acting<'_>,
        input: &PreviewAutomationTypeInput,
        keys: impl Future<Output = Result<(), PageError>>,
    ) -> Result<(), OperationError> {
        if let Ok(sent) = tokio::time::timeout_at(acting.deadline, keys).await {
            return Ok(sent?);
        }
        acting.page().keyboard().let_go().await;
        Err(self.late(acting, input))
    }

    async fn type_text(
        &self,
        acting: &Acting<'_>,
        field: &Element,
        input: &PreviewAutomationTypeInput,
        named: bool,
    ) -> Result<(), OperationError> {
        let keyboard = acting.page().keyboard();
        if input.clear == Some(true) {
            if named {
                acting.fill(field, "").await?;
            } else {
                self.require_focus(acting, input).await?;
                self.sent(acting, input, keyboard.press("Control+A"))
                    .await?;
                self.require_focus(acting, input).await?;
                self.sent(acting, input, keyboard.press("Delete")).await?;
            }
        }
        // One call for the whole text could not be ended when the focus leaves the field.
        for key in keys(&input.text) {
            // A document does not see the keys that go to another frame.
            if self.sent.load(Ordering::Relaxed) == 0 || acting.page().frame_count() > 1 {
                self.require_focus(acting, input).await?;
            } else {
                self.check_time(acting, input)?;
            }
            if self.interrupted.load(Ordering::Acquire) {
                return Err(self.lost_focus(input));
            }
            if key.starts_with(['\r', '\n']) {
                self.sent(acting, input, keyboard.insert(key)).await?;
            } else {
                self.sent(acting, input, keyboard.write(key)).await?;
            }
            self.sent
                .fetch_add(key.encode_utf16().count(), Ordering::Relaxed);
        }
        Ok(())
    }
}

/// A text as it is typed: letter by letter, line ends together.
fn keys(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let length = if matches!(first, '\r' | '\n') {
            rest.find(|letter| !matches!(letter, '\r' | '\n'))
                .unwrap_or(rest.len())
        } else {
            first.len_utf8()
        };
        let (key, after) = rest.split_at(length);
        rest = after;
        Some(key)
    })
}

#[cfg(test)]
mod tests {
    use super::keys;

    #[test]
    fn a_text_is_typed_by_letters_and_line_ends() {
        let typed: Vec<&str> = keys("aö\r\n\n😀b").collect();
        assert_eq!(typed, ["a", "ö", "\r\n\n", "😀", "b"]);
    }
}
