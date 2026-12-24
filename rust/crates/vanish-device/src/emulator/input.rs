//! What an emulator is told. It takes touches as its glass has them, however the device is turned.

use std::time::Duration;

use prost::Message;
use tokio::time::Instant;
use vanish_device_wire::{Button, Key, TouchPhase};

use super::control::{ClipData, Control, ControlError, Empty};
use crate::act::Act;
use crate::adb::Adb;
use crate::scrcpy::key_code;

const EVDEV: i32 = 1;
const PRESS_DOWN: i32 = 0;
const PRESS_UP: i32 = 1;
const PRESS: i32 = 2;

const CONTROL_KEY: i32 = 29;
const SHIFT_KEY: i32 = 42;

/// The finger that scrolls for the mouse wheel, which emulators do not pass on. No viewer has it.
const SCROLLER: i32 = 10;
/// A line of a list, in parts of the longer side.
const LINE: f64 = 0.02;
/// It has to move this far before an app takes it for scrolling and not for a tap.
const SLOP: f64 = 0.012;
/// A list only starts to scroll with the first movement it sees and moves with the next. It sees what
/// comes within one of its frames as one.
const SEEN: Duration = Duration::from_millis(40);
/// It rests before it leaves, so that the list does not go on by itself.
const REST: Duration = Duration::from_millis(120);
/// Near the edge a finger means the system's gestures.
const EDGE: f64 = 0.06;

#[derive(Clone, PartialEq, Message)]
struct Touch {
    #[prost(int32, tag = "1")]
    x: i32,
    #[prost(int32, tag = "2")]
    y: i32,
    #[prost(int32, tag = "3")]
    identifier: i32,
    #[prost(int32, tag = "4")]
    pressure: i32,
}

#[derive(Clone, PartialEq, Message)]
struct TouchEvent {
    #[prost(message, repeated, tag = "1")]
    touches: Vec<Touch>,
}

#[derive(Clone, PartialEq, Message)]
struct KeyboardEvent {
    #[prost(int32, tag = "1")]
    code_type: i32,
    #[prost(int32, tag = "2")]
    event_type: i32,
    #[prost(int32, tag = "3")]
    key_code: i32,
    #[prost(string, tag = "4")]
    key: String,
    #[prost(string, tag = "5")]
    text: String,
}

pub(crate) struct Input {
    /// The pixels of the upright screen.
    size: (u32, u32),
    turns: u8,
    scrolling: Option<Scrolling>,
    adb: Adb,
    serial: String,
}

struct Scrolling {
    x: f64,
    y: f64,
    until: Instant,
}

/// Where the glass is touched for a point of the picture, both in parts of their sides.
fn on_glass(turns: u8, x: f64, y: f64) -> (f64, f64) {
    match turns {
        1 => (1.0 - y, x),
        2 => (1.0 - x, 1.0 - y),
        3 => (y, 1.0 - x),
        _ => (x, y),
    }
}

impl Input {
    pub(crate) async fn new(
        control: &Control,
        adb: Adb,
        serial: String,
    ) -> Result<Self, ControlError> {
        Ok(Self {
            size: control.natural_size().await?,
            turns: 0,
            scrolling: None,
            adb,
            serial,
        })
    }

    /// How the pictures are turned from here on.
    pub(crate) fn turned(&mut self, turns: u8) {
        self.turns = turns;
    }

    /// When [`Input::rest`] is due.
    pub(crate) fn resting(&self) -> Option<Instant> {
        self.scrolling.as_ref().map(|scrolling| scrolling.until)
    }

    /// Lifts the finger that scrolled.
    pub(crate) async fn rest(&mut self, control: &Control) -> Result<(), ControlError> {
        match self.scrolling.take() {
            Some(at) => self.touch(control, SCROLLER, at.x, at.y, 0).await,
            None => Ok(()),
        }
    }

    pub(crate) async fn act(&mut self, control: &Control, act: Act) -> Result<(), ControlError> {
        match act {
            Act::Touch {
                phase,
                x,
                y,
                finger,
            } => {
                if phase == TouchPhase::Down {
                    self.rest(control).await?;
                }
                let pressure = match phase {
                    TouchPhase::Down | TouchPhase::Move => 1,
                    TouchPhase::Up | TouchPhase::Cancel => 0,
                };
                self.touch(control, i32::from(finger), x, y, pressure).await
            }
            Act::Scroll {
                x,
                y,
                delta_x,
                delta_y,
            } => self.scroll(control, (x, y), (delta_x, delta_y)).await,
            Act::Button(button) => self.button(control, button).await,
            Act::Key { key, shift } => self.key(control, key, shift).await,
            Act::Text(text) => self.write(control, text).await,
        }
    }

    async fn touch(
        &self,
        control: &Control,
        identifier: i32,
        x: f64,
        y: f64,
        pressure: i32,
    ) -> Result<(), ControlError> {
        let (x, y) = on_glass(self.turns, x, y);
        let pixel = |part: f64, side: u32| (part * f64::from(side.saturating_sub(1))) as i32;
        let event = TouchEvent {
            touches: vec![Touch {
                x: pixel(x, self.size.0),
                y: pixel(y, self.size.1),
                identifier,
                pressure,
            }],
        };
        control.call::<Empty>("sendTouch", &event).await?;
        Ok(())
    }

    async fn scroll(
        &mut self,
        control: &Control,
        (x, y): (f64, f64),
        (right, down): (f64, f64),
    ) -> Result<(), ControlError> {
        let (width, height) = if self.turns.is_multiple_of(2) {
            self.size
        } else {
            (self.size.1, self.size.0)
        };
        // The same way on the glass in both directions.
        let longer = f64::from(width.max(height));
        let (right, down) = (
            right * LINE * longer / f64::from(width.max(1)),
            down * LINE * longer / f64::from(height.max(1)),
        );
        let inside = |part: f64| part.clamp(EDGE, 1.0 - EDGE);
        let edge = |at: &Scrolling| {
            let (x, y) = (at.x - right, at.y - down);
            x != inside(x) || y != inside(y)
        };
        if self.scrolling.as_ref().is_some_and(edge) {
            self.rest(control).await?;
        }
        let mut at = match self.scrolling.take() {
            Some(at) => at,
            None => {
                let at = Scrolling {
                    x: inside(x),
                    y: inside(y),
                    until: Instant::now(),
                };
                self.touch(control, SCROLLER, at.x, at.y, 1).await?;
                let slop = |delta: f64| {
                    if delta == 0.0 {
                        0.0
                    } else {
                        SLOP.copysign(delta)
                    }
                };
                let at = Scrolling {
                    x: at.x - slop(right),
                    y: at.y - slop(down),
                    ..at
                };
                self.touch(control, SCROLLER, at.x, at.y, 1).await?;
                tokio::time::sleep(SEEN).await;
                at
            }
        };
        at.x = inside(at.x - right);
        at.y = inside(at.y - down);
        at.until = Instant::now() + REST;
        self.touch(control, SCROLLER, at.x, at.y, 1).await?;
        self.scrolling = Some(at);
        Ok(())
    }

    async fn press(&self, control: &Control, code: i32, event: i32) -> Result<(), ControlError> {
        let event = KeyboardEvent {
            code_type: EVDEV,
            event_type: event,
            key_code: code,
            ..KeyboardEvent::default()
        };
        control.call::<Empty>("sendKey", &event).await?;
        Ok(())
    }

    async fn button(&self, control: &Control, button: Button) -> Result<(), ControlError> {
        let name = match button {
            Button::Home => "GoHome",
            Button::Back => "GoBack",
            Button::Recents => "AppSwitch",
            Button::Power => "Power",
            Button::VolumeUp => "AudioVolumeUp",
            Button::VolumeDown => "AudioVolumeDown",
        };
        let event = KeyboardEvent {
            event_type: PRESS,
            key: name.to_owned(),
            ..KeyboardEvent::default()
        };
        control.call::<Empty>("sendKey", &event).await?;
        Ok(())
    }

    async fn key(&self, control: &Control, key: Key, shift: bool) -> Result<(), ControlError> {
        let (code, with_control) = match key {
            Key::Enter => (28, false),
            Key::Tab => (15, false),
            Key::Backspace => (14, false),
            Key::Delete => (111, false),
            Key::Left => (105, false),
            Key::Right => (106, false),
            Key::Up => (103, false),
            Key::Down => (108, false),
            Key::Escape => (1, false),
            Key::SelectAll => (30, true),
            Key::Copy => (46, true),
            Key::Cut => (45, true),
            Key::Paste => (47, true),
            Key::Undo => (44, true),
            // On an emulator's keyboard these keys are Home and End of a phone.
            Key::Home | Key::End | Key::PageUp | Key::PageDown => {
                return self.by_adb(key, shift).await;
            }
        };
        let held = [(CONTROL_KEY, with_control), (SHIFT_KEY, shift)];
        let held = || held.into_iter().filter(|(_, held)| *held);
        for (code, _) in held() {
            self.press(control, code, PRESS_DOWN).await?;
        }
        let pressed = self.press(control, code, PRESS).await;
        for (code, _) in held() {
            self.press(control, code, PRESS_UP).await?;
        }
        pressed
    }

    async fn by_adb(&self, key: Key, shift: bool) -> Result<(), ControlError> {
        let (code, _) = key_code(key);
        let command = if shift {
            format!("input keycombination 59 {code}")
        } else {
            format!("input keyevent {code}")
        };
        if let Err(error) = self.adb.text(&self.serial, &command).await {
            tracing::debug!(%error, "a key was not pressed");
        }
        Ok(())
    }

    pub(crate) async fn write(&self, control: &Control, text: String) -> Result<(), ControlError> {
        // Its keyboard has only these letters; anything else is pasted.
        if text.bytes().all(|byte| matches!(byte, b' '..=b'~')) {
            let event = KeyboardEvent {
                event_type: PRESS,
                text,
                ..KeyboardEvent::default()
            };
            control.call::<Empty>("sendKey", &event).await?;
            return Ok(());
        }
        control
            .call::<Empty>("setClipboard", &ClipData { text })
            .await?;
        // The clipboard of the device changes a moment after this one.
        tokio::time::sleep(Duration::from_millis(150)).await;
        self.key(control, Key::Paste, false).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_picture_is_touched_where_it_shows() {
        // Measured: turned to the left, the glass at 200 of 1080 and 400 of 2400 is the picture at
        // 400 of 2400 and 880 of 1080.
        let (x, y) = on_glass(1, 400.0 / 2400.0, 880.0 / 1080.0);
        assert!((x - 200.0 / 1080.0).abs() < 0.001 && (y - 400.0 / 2400.0).abs() < 0.001);
        for turns in 0..4 {
            let back = |(x, y): (f64, f64)| on_glass((4 - turns) % 4, x, y);
            let (x, y) = back(on_glass(turns, 0.2, 0.3));
            assert!((x - 0.2).abs() < 1e-9 && (y - 0.3).abs() < 1e-9, "{turns}");
        }
    }
}
