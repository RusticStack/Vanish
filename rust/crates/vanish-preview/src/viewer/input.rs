//! What the viewer who controls a tab does in it.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::join_all;
use serde_json::json;
use tokio::time::Instant;
use vanish_contracts::PreviewViewportSetting;
use vanish_preview_wire::address;
use vanish_preview_wire::stream::{FromServer, FromViewer, KeyAction, MouseAction, MouseButton};

use super::keep::Wish;
use super::note::Noting;
use super::select::{self, Menu, Press};
use super::{End, Viewer, lock, place};
use crate::cdp::Ignored;
use crate::error::OperationError;
use crate::page::{MAIN, PageError, Size, WaitUntil, World};
use crate::tabs::{NAVIGATION_TIMEOUT, Tab};
use crate::text::graphemes;
use crate::time::now_ms;

const EDITABLE: &str = include_str!("editableAtPoint.js");
/// Input that waits while a page does not answer. A viewer that sends more starts over.
const WAITING: usize = 1024;
const TEXT_LIMIT: usize = 10_000;
/// How long the next input waits for what a copy key copied.
const COPY_WAIT: Duration = Duration::from_millis(300);
const MIN_SIZE: f64 = 100.0;

/// What a viewer holds down, and what it still wants to do.
#[derive(Default)]
pub(super) struct Hands {
    waiting: VecDeque<FromViewer>,
    working: bool,
    /// By code: the key and the code.
    keys: HashMap<String, (String, String)>,
    buttons: HashMap<MouseButton, (f64, f64)>,
    press: Option<Press>,
    /// Where the right button went down.
    place: Option<Press>,
    pub(super) menu: Option<Menu>,
    pub(super) note: Option<Noting>,
    /// Matches of a search are marked.
    pub(super) finding: bool,
    /// A picture or a video is being made.
    pub(super) keeping: bool,
    /// The last millisecond in which a copy key was pressed.
    copied: i64,
}

fn button_name(button: MouseButton) -> &'static str {
    match button {
        MouseButton::None => "none",
        MouseButton::Left => "left",
        MouseButton::Middle => "middle",
        MouseButton::Right => "right",
    }
}

/// Bits the browser does not know mean nothing.
fn known(modifiers: u8) -> u8 {
    if modifiers < 16 { modifiers } else { 0 }
}

/// The editing command of a key: a headless browser has none of its own for the Mac's keys and
/// for copying.
fn editing_command(key: &str, modifiers: u8) -> Option<&'static str> {
    let modifier = modifiers & 0b0111;
    if modifier != 2 && modifier != 4 {
        return None;
    }
    match (key.to_ascii_lowercase().as_str(), modifier) {
        ("c", _) => Some("copy"),
        ("x", _) => Some("cut"),
        ("a", 4) => Some("selectAll"),
        ("z", 4) if modifiers & 8 != 0 => Some("redo"),
        ("z", 4) => Some("undo"),
        _ => None,
    }
}

/// Merges a movement into the one that still waits before it. Whether it did.
fn merge(waiting: Option<&mut FromViewer>, next: &FromViewer) -> bool {
    let sign = |number: f64| (number > 0.0, number < 0.0);
    match (waiting, next) {
        (
            Some(FromViewer::Mouse {
                action: MouseAction::Move,
                x,
                y,
                button: MouseButton::None,
                buttons: 0,
                modifiers,
                ..
            }),
            FromViewer::Mouse {
                action: MouseAction::Move,
                x: next_x,
                y: next_y,
                button: MouseButton::None,
                buttons: 0,
                modifiers: same,
                ..
            },
        ) if modifiers == same => {
            (*x, *y) = (*next_x, *next_y);
            true
        }
        // A reversal stays separate, so that scrolling that ends at an edge behaves as if unmerged.
        (
            Some(FromViewer::Wheel {
                x,
                y,
                delta_x,
                delta_y,
                modifiers,
            }),
            FromViewer::Wheel {
                x: next_x,
                y: next_y,
                delta_x: more_x,
                delta_y: more_y,
                modifiers: same,
            },
        ) if (*x, *y, &*modifiers) == (*next_x, *next_y, same)
            && sign(*delta_x) == sign(*more_x)
            && sign(*delta_y) == sign(*more_y) =>
        {
            *delta_x += more_x;
            *delta_y += more_y;
            true
        }
        // The text went on before the page was searched for it.
        (Some(last @ FromViewer::Find { .. }), FromViewer::Find { step: 0, .. }) => {
            *last = next.clone();
            true
        }
        _ => false,
    }
}

impl Viewer {
    /// Does what the viewer wants, in its turn.
    pub(super) fn act(&self, message: FromViewer) {
        let (Some(tab), Some(viewer)) = (self.tab.upgrade(), self.this.upgrade()) else {
            return;
        };
        let runtime = tab.runtime.clone();
        match message {
            FromViewer::TakeControl => {
                // Another viewer who has it is shown by what is told.
                let taken = tab.control.take(self.id);
                tab.tell_control();
                if taken.is_ok() {
                    runtime.spawn(async move {
                        if tab.control.human(viewer.id).await.is_ok() {
                            tab.tell_chooser();
                        }
                    });
                }
            }
            FromViewer::ReleaseControl => {
                runtime.spawn(async move {
                    let released = tab.control.release(viewer.id, || tab.tell_control()).await;
                    match released {
                        Ok(_turn) => {
                            viewer.let_go().await;
                            *lock(&viewer.wanted) = None;
                        }
                        Err(_) => tab.tell_control(),
                    }
                });
            }
            FromViewer::AnswerDialog(answer) => {
                if tab.control.controller() != Some(self.id) {
                    return;
                }
                runtime.spawn(async move {
                    if tab.answer_dialog(&answer).await.is_err() {
                        tab.tell_control();
                    }
                });
            }
            // Both need no control: the page hears of neither.
            FromViewer::Shoot => {
                runtime.spawn(async move { viewer.keep(&tab, Wish::Picture).await });
            }
            FromViewer::Record { on } => {
                runtime.spawn(async move { viewer.keep(&tab, Wish::Record(on)).await });
            }
            message => {
                let leaves = matches!(
                    message,
                    FromViewer::Navigate { .. }
                        | FromViewer::History { .. }
                        | FromViewer::Reload { .. }
                );
                let start = {
                    let mut hands = lock(&self.hands);
                    if !merge(hands.waiting.back_mut(), &message) {
                        hands.waiting.push_back(message);
                    }
                    if hands.waiting.len() > WAITING {
                        drop(hands);
                        self.end(End::Reconnect);
                        return;
                    }
                    !std::mem::replace(&mut hands.working, true)
                };
                if start {
                    runtime.spawn(viewer.work(tab));
                } else if leaves && tab.control.controller() == Some(self.id) {
                    // A page that hangs never answers the input before this one.
                    runtime.spawn(async move { tab.leave_busy_page(None).await });
                }
            }
        }
    }

    async fn work(self: Arc<Self>, tab: Arc<Tab>) {
        loop {
            let next = {
                let mut hands = lock(&self.hands);
                match hands.waiting.pop_front() {
                    Some(next) => next,
                    None => {
                        hands.working = false;
                        return;
                    }
                }
            };
            let done = async {
                let _turn = tab.control.human(self.id).await?;
                self.perform(&tab, next).await
            };
            if done.await.is_err() {
                tab.tell_control();
            }
        }
    }

    async fn perform(&self, tab: &Arc<Tab>, message: FromViewer) -> Result<(), OperationError> {
        let Some(message) = self.note(tab, message).await? else {
            return Ok(());
        };
        match message {
            FromViewer::Mouse {
                action,
                x,
                y,
                button,
                buttons,
                click_count,
                modifiers,
            } => {
                let left = button == MouseButton::Left;
                let right = button == MouseButton::Right;
                let answers = tab.state().dialog.is_none();
                if left && action == MouseAction::Down {
                    let press = if answers {
                        select::guard(&tab.page, x, y).await
                    } else {
                        None
                    };
                    lock(&self.hands).press.clone_from(&press);
                }
                if right && action == MouseAction::Down && answers {
                    let place = place::look(&tab.page, x, y).await;
                    lock(&self.hands).place = place;
                }
                let sent = self
                    .session
                    .call::<Ignored>(
                        "Input.dispatchMouseEvent",
                        json!({
                            "type": match action {
                                MouseAction::Down => "mousePressed",
                                MouseAction::Up => "mouseReleased",
                                MouseAction::Move => "mouseMoved",
                            },
                            "x": x,
                            "y": y,
                            "button": button_name(button),
                            "buttons": buttons,
                            "clickCount": click_count
                                .unwrap_or(u8::from(action != MouseAction::Move)),
                            "modifiers": known(modifiers),
                        }),
                    )
                    .await;
                let press = lock(&self.hands).press.clone();
                if left
                    && action == MouseAction::Down
                    && let Some(press) = &press
                {
                    select::stop(&tab.page, press).await;
                }
                sent?;
                {
                    let mut hands = lock(&self.hands);
                    match action {
                        MouseAction::Down if button != MouseButton::None => {
                            hands.buttons.insert(button, (x, y));
                        }
                        MouseAction::Up => {
                            hands.buttons.remove(&button);
                        }
                        _ => {}
                    }
                    if left && action == MouseAction::Up {
                        hands.press = None;
                    }
                }
                if left
                    && action == MouseAction::Up
                    && let Some(press) = press
                {
                    self.offer_menu(&tab.page, press).await;
                }
                if right && action == MouseAction::Up {
                    let place = lock(&self.hands).place.take();
                    if let Some(place) = place {
                        self.tell_place(&tab.page, place, x, y).await;
                    }
                }
            }
            FromViewer::Wheel {
                x,
                y,
                delta_x,
                delta_y,
                modifiers,
            } => {
                lock(&self.video).scrolled = Some(Instant::now());
                // The options sit where the select was; a scroll moves it away from them.
                self.withdraw_menu();
                self.session
                    .call::<Ignored>(
                        "Input.dispatchMouseEvent",
                        json!({
                            "type": "mouseWheel",
                            "x": x,
                            "y": y,
                            "deltaX": delta_x,
                            "deltaY": delta_y,
                            "modifiers": known(modifiers),
                        }),
                    )
                    .await?;
            }
            FromViewer::Key {
                action,
                key,
                code,
                text,
                modifiers,
                key_code,
            } => {
                let held = if code.is_empty() {
                    key.clone()
                } else {
                    code.clone()
                };
                let modifiers = known(modifiers);
                if action == KeyAction::Up {
                    let sent = self.key_up(&key, &code, modifiers).await;
                    lock(&self.hands).keys.remove(&held);
                    return sent;
                }
                self.key_down(tab, &key, &code, text.as_deref(), modifiers, key_code)
                    .await?;
                lock(&self.hands).keys.insert(held, (key, code));
            }
            FromViewer::Text { text } => {
                if !text.is_empty() {
                    self.session
                        .call::<Ignored>(
                            "Input.insertText",
                            json!({ "text": graphemes(&text, TEXT_LIMIT) }),
                        )
                        .await?;
                }
            }
            FromViewer::Resize { width, height } => self.resize(tab, width, height).await?,
            FromViewer::Viewport { setting } => {
                if let Some(service) = tab.service.upgrade() {
                    service
                        .manager
                        .resize(&tab.thread, &tab.id, setting.clone())?;
                }
                tab.apply_setting(setting).await?;
            }
            FromViewer::ChooseOption { id, index } => {
                self.choose_option(&tab.page, &id, index).await;
            }
            FromViewer::Probe { x, y } => {
                let world = tab.page.world(MAIN, World::Own).await?;
                let editable = world.call(EDITABLE, vec![x.into(), y.into()]).await?;
                self.push(FromServer::Probe { x, y, editable });
            }
            FromViewer::Find { query, step } => self.find(tab, &query, step).await,
            FromViewer::Navigate { .. }
            | FromViewer::History { .. }
            | FromViewer::Reload { .. }
            | FromViewer::StopLoading => self.travel(tab, message).await?,
            FromViewer::Ack
            | FromViewer::Pause
            | FromViewer::Resume
            | FromViewer::FrameCap { .. }
            | FromViewer::TakeControl
            | FromViewer::ReleaseControl
            | FromViewer::AnswerDialog(_)
            | FromViewer::Note { .. }
            | FromViewer::NoteStyle { .. }
            | FromViewer::NoteDone
            | FromViewer::Shoot
            | FromViewer::Record { .. }
            | FromViewer::Console { .. } => {}
        }
        Ok(())
    }

    /// A navigation that hangs must not block a corrected address or other input, so nobody waits
    /// for it here.
    async fn travel(&self, tab: &Arc<Tab>, message: FromViewer) -> Result<(), OperationError> {
        let go = |url: String| {
            let tab = Arc::clone(tab);
            async move {
                let page = tab.page.clone();
                let going = page.goto(&url, WaitUntil::Commit, NAVIGATION_TIMEOUT);
                // Everyone is told of a failure by the page's events.
                let _ = tab.unless_sign_in(going).await;
            }
        };
        match message {
            FromViewer::Navigate { url } => {
                let url = address::normalize(&url)?;
                tab.state().first_url = None;
                tab.leave_busy_page(None).await;
                tab.control.track_until_handoff(go(url));
            }
            FromViewer::History { delta } => {
                if delta < 0 {
                    let history = tab.page.history().await;
                    if !history.is_ok_and(|history| history.can_go_back()) {
                        return Ok(());
                    }
                }
                tab.state().first_url = None;
                tab.leave_busy_page(None).await;
                let tab_ = Arc::clone(tab);
                tab.control.track_until_handoff(async move {
                    let by = if delta < 0 { -1 } else { 1 };
                    let page = tab_.page.clone();
                    let going = page.go(by, WaitUntil::Commit, NAVIGATION_TIMEOUT);
                    let _ = tab_.unless_sign_in(async { going.await.map(drop) }).await;
                });
            }
            FromViewer::StopLoading => {
                let generation = {
                    let mut state = tab.state();
                    state.stopped = Some(state.generation);
                    state.generation
                };
                self.session
                    .call::<Ignored>("Page.stopLoading", json!({}))
                    .await?;
                // A document that is there already ends without an event.
                tab.settle_stopped(generation);
            }
            FromViewer::Reload { ignore_cache } => {
                let crashed = {
                    let mut state = tab.state();
                    state.first_url = None;
                    let crash = state.crash.as_ref().map(|crash| crash.url.clone());
                    crash.map(|url| state.crashed_url.clone().unwrap_or(url))
                };
                if let Some(url) = crashed {
                    tab.control.track_until_handoff(go(url));
                    return Ok(());
                }
                tab.leave_busy_page(None).await;
                if ignore_cache {
                    self.session
                        .call::<Ignored>("Page.reload", json!({ "ignoreCache": true }))
                        .await?;
                    return Ok(());
                }
                let tab_ = Arc::clone(tab);
                tab.control.track_until_handoff(async move {
                    let page = tab_.page.clone();
                    let going = page.reload(WaitUntil::Commit, NAVIGATION_TIMEOUT);
                    let _ = tab_.unless_sign_in(going).await;
                });
            }
            _ => {}
        }
        Ok(())
    }

    // Clamped to sizes far below the limits.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    async fn resize(&self, tab: &Tab, width: f64, height: f64) -> Result<(), OperationError> {
        let (width, height) = (width.round().min(3840.0), height.round().min(2160.0));
        // Also false for what is no number.
        if !(width >= MIN_SIZE && height >= MIN_SIZE) {
            return Ok(());
        }
        let size = Size {
            width: width as u32,
            height: height as u32,
        };
        let Some(service) = tab.service.upgrade() else {
            return Ok(());
        };
        *lock(&self.wanted) = Some((service.number(), size));
        let fill = matches!(tab.state().setting, PreviewViewportSetting::Fill(_));
        if fill && tab.page.viewport() != size {
            tab.page.set_viewport(size).await?;
            tab.tell_viewport();
        }
        Ok(())
    }

    async fn key_up(&self, key: &str, code: &str, modifiers: u8) -> Result<(), OperationError> {
        self.session
            .call::<Ignored>(
                "Input.dispatchKeyEvent",
                json!({ "type": "keyUp", "key": key, "code": code, "modifiers": modifiers }),
            )
            .await?;
        Ok(())
    }

    async fn key_down(
        &self,
        tab: &Arc<Tab>,
        key: &str,
        code: &str,
        text: Option<&str>,
        modifiers: u8,
        key_code: Option<u32>,
    ) -> Result<(), OperationError> {
        let command = editing_command(key, modifiers);
        let copies = matches!(command, Some("copy" | "cut"));
        if copies {
            // Each copy key has its milliseconds for itself, so that what is read belongs to it.
            while now_ms() <= lock(&self.hands).copied {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        let since = now_ms();
        let text = text.filter(|text| !text.is_empty());
        let mut event = json!({
            "type": if text.is_some() { "keyDown" } else { "rawKeyDown" },
            "key": key,
            "code": code,
            "modifiers": modifiers,
            "windowsVirtualKeyCode": key_code.unwrap_or_else(|| {
                let mut letters = key.chars();
                match (letters.next(), letters.next()) {
                    (Some(letter), None) => {
                        letter.to_uppercase().next().map_or(0, |letter| letter as u32)
                    }
                    _ => 0,
                }
            }),
        });
        if let Some(event) = event.as_object_mut() {
            if let Some(text) = text {
                event.insert("text".to_owned(), text.into());
                event.insert("unmodifiedText".to_owned(), text.into());
            }
            if let Some(command) = command {
                event.insert("commands".to_owned(), json!([command]));
            }
        }
        self.session
            .call::<Ignored>("Input.dispatchKeyEvent", event)
            .await?;
        if !copies {
            return Ok(());
        }
        let until = now_ms();
        lock(&self.hands).copied = until;
        let Some(viewer) = self.this.upgrade() else {
            return Ok(());
        };
        let tab = Arc::clone(tab);
        let runtime = tab.runtime.clone();
        let read = runtime.spawn(async move {
            if let Some(text) = tab.take_copied(since, until).await {
                viewer.push(FromServer::Clipboard { text });
            }
        });
        // A frame that is busy answers late, which must not hold the next input.
        let _ = tokio::time::timeout(COPY_WAIT, read).await;
        Ok(())
    }

    /// Lets go of all the viewer holds down, of the note it did not finish and of its search.
    pub(super) async fn let_go(&self) {
        let (keys, buttons) = {
            let mut hands = lock(&self.hands);
            hands.press = None;
            (
                std::mem::take(&mut hands.keys),
                std::mem::take(&mut hands.buttons),
            )
        };
        for (key, code) in keys.into_values() {
            // The page may be gone.
            let _ = self.key_up(&key, &code, 0).await;
        }
        for (button, (x, y)) in buttons {
            let _ = self
                .session
                .call::<Ignored>(
                    "Input.dispatchMouseEvent",
                    json!({
                        "type": "mouseReleased",
                        "button": button_name(button),
                        "x": x,
                        "y": y,
                        "buttons": 0,
                        "clickCount": 1,
                    }),
                )
                .await;
        }
        self.withdraw_menu();
        if let Some(tab) = self.tab.upgrade() {
            self.end_note(&tab.page).await;
            self.end_find(&tab).await;
        }
    }
}

impl Tab {
    /// Ends a script that keeps the page from answering: a navigation would wait for it for ever.
    pub(crate) async fn leave_busy_page(&self, budget: Option<Duration>) {
        // A dialog keeps it from answering too, and is answered by who sees it.
        let answers = self.state().dialog.is_none();
        if answers {
            self.page.stop_busy_script(budget).await;
        }
    }

    /// What a copy key copied between two times, in whichever frame.
    async fn take_copied(&self, since: i64, until: i64) -> Option<String> {
        let taken = self.page.frames().into_iter().map(|frame| async move {
            let world = self.page.world(frame, World::Own).await?;
            world
                .evaluate::<String>(&format!("globalThis.takeCopy?.({since}, {until}) ?? ''"))
                .await
        });
        join_all(taken)
            .await
            .into_iter()
            .filter_map(Result::<String, PageError>::ok)
            .find(|text| !text.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hover(x: f64, modifiers: u8) -> FromViewer {
        FromViewer::Mouse {
            action: MouseAction::Move,
            x,
            y: 0.0,
            button: MouseButton::None,
            buttons: 0,
            click_count: None,
            modifiers,
        }
    }

    fn wheel(delta_y: f64) -> FromViewer {
        FromViewer::Wheel {
            x: 1.0,
            y: 1.0,
            delta_x: 0.0,
            delta_y,
            modifiers: 0,
        }
    }

    #[test]
    fn movements_that_wait_become_one() {
        let mut waiting = hover(1.0, 0);
        assert!(merge(Some(&mut waiting), &hover(5.0, 0)));
        assert_eq!(waiting, hover(5.0, 0));
        assert!(!merge(Some(&mut waiting), &hover(6.0, 8)));
        assert!(!merge(Some(&mut waiting), &wheel(1.0)));
        let mut waiting = wheel(10.0);
        assert!(merge(Some(&mut waiting), &wheel(5.0)));
        assert_eq!(waiting, wheel(15.0));
        assert!(!merge(Some(&mut waiting), &wheel(-5.0)), "a reversal");
        assert!(!merge(None, &wheel(1.0)));
    }

    #[test]
    fn copy_keys_are_commands_everywhere_and_the_others_on_the_mac_only() {
        assert_eq!(editing_command("c", 2), Some("copy"));
        assert_eq!(editing_command("X", 4), Some("cut"));
        assert_eq!(editing_command("a", 4), Some("selectAll"));
        assert_eq!(editing_command("z", 12), Some("redo"));
        assert_eq!(editing_command("z", 4), Some("undo"));
        assert_eq!(editing_command("a", 2), None);
        assert_eq!(editing_command("c", 0), None);
        assert_eq!(editing_command("c", 3), None);
    }
}
