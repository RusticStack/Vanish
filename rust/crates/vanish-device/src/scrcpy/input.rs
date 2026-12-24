//! What a phone is told, as scrcpy's server reads it.

use crate::act::Act;
use vanish_device_wire::{Button, Key, TouchPhase};

const KEYCODE: u8 = 0;
const TEXT: u8 = 1;
const TOUCH: u8 = 2;
const SCROLL: u8 = 3;
const BACK_OR_SCREEN_ON: u8 = 4;
const SET_CLIPBOARD: u8 = 9;

/// The longest text it takes at once.
const LONGEST_TEXT: usize = 300;

const DOWN: u8 = 0;
const UP: u8 = 1;
const MOVE: u8 = 2;
const CANCEL: u8 = 3;

const SHIFT: u32 = 0x41;
const SHIFT_KEY: u32 = 59;
const CONTROL: u32 = 0x3000;

/// Lines that one step of a mouse wheel scrolls.
const LINES: f64 = 3.0;

/// The messages for one act, for pictures of this size: a position counts in them.
pub(crate) fn messages(act: &Act, (width, height): (u16, u16)) -> Vec<Vec<u8>> {
    let position = |message: &mut Vec<u8>, x: f64, y: f64| {
        for (part, length) in [(x, width), (y, height)] {
            message.extend(((part * f64::from(length)) as i32).to_be_bytes());
        }
        message.extend(width.to_be_bytes());
        message.extend(height.to_be_bytes());
    };
    match act {
        Act::Touch {
            phase,
            x,
            y,
            finger,
        } => {
            let (action, pressure) = match phase {
                TouchPhase::Down => (DOWN, u16::MAX),
                TouchPhase::Move => (MOVE, u16::MAX),
                TouchPhase::Up => (UP, 0),
                TouchPhase::Cancel => (CANCEL, 0),
            };
            let mut message = vec![TOUCH, action];
            message.extend(u64::from(*finger).to_be_bytes());
            position(&mut message, *x, *y);
            message.extend(pressure.to_be_bytes());
            // No mouse button: it is a finger.
            message.extend([0; 8]);
            vec![message]
        }
        Act::Scroll {
            x,
            y,
            delta_x,
            delta_y,
        } => {
            let mut message = vec![SCROLL];
            position(&mut message, *x, *y);
            // Up and right are positive there, and 16 steps the most.
            for delta in [*delta_x, -*delta_y] {
                let part = (delta / LINES / 16.0).clamp(-1.0, 1.0);
                message.extend(((part * f64::from(i16::MAX)) as i16).to_be_bytes());
            }
            message.extend([0; 4]);
            vec![message]
        }
        // It turns the screen on first when it is off.
        Act::Button(Button::Back) => {
            vec![vec![BACK_OR_SCREEN_ON, DOWN], vec![BACK_OR_SCREEN_ON, UP]]
        }
        Act::Button(button) => press(button_code(*button), 0),
        Act::Key { key, shift } => {
            let (code, meta) = key_code(*key);
            if !shift {
                return press(code, meta);
            }
            // A text is only selected while the key itself is held.
            let mut messages = vec![key_event(DOWN, SHIFT_KEY, SHIFT)];
            messages.extend(press(code, meta | SHIFT));
            messages.push(key_event(UP, SHIFT_KEY, 0));
            messages
        }
        Act::Text(text) => write(text),
    }
}

fn press(code: u32, meta: u32) -> Vec<Vec<u8>> {
    vec![key_event(DOWN, code, meta), key_event(UP, code, meta)]
}

fn key_event(action: u8, code: u32, meta: u32) -> Vec<u8> {
    let mut message = vec![KEYCODE, action];
    for number in [code, 0, meta] {
        message.extend(number.to_be_bytes());
    }
    message
}

fn write(text: &str) -> Vec<Vec<u8>> {
    let length = |text: &str| u32::try_from(text.len()).unwrap_or(u32::MAX).to_be_bytes();
    // Its keyboard has only the letters of one; anything else is pasted.
    if text.bytes().all(|byte| matches!(byte, b' '..=b'~')) {
        return text
            .as_bytes()
            .chunks(LONGEST_TEXT)
            .map(|part| {
                let part = String::from_utf8_lossy(part);
                let mut message = vec![TEXT];
                message.extend(length(&part));
                message.extend(part.as_bytes());
                message
            })
            .collect();
    }
    // Without a number of ours it does not answer.
    let mut message = vec![SET_CLIPBOARD];
    message.extend([0; 8]);
    message.push(1);
    message.extend(length(text));
    message.extend(text.as_bytes());
    vec![message]
}

pub(crate) fn button_code(button: Button) -> u32 {
    match button {
        Button::Home => 3,
        Button::Back => 4,
        Button::Recents => 187,
        Button::Power => 26,
        Button::VolumeUp => 24,
        Button::VolumeDown => 25,
    }
}

/// Android's number of a key and what is held down with it.
pub(crate) fn key_code(key: Key) -> (u32, u32) {
    let code = match key {
        Key::Enter => 66,
        Key::Tab => 61,
        Key::Backspace => 67,
        Key::Delete => 112,
        Key::Left => 21,
        Key::Right => 22,
        Key::Up => 19,
        Key::Down => 20,
        Key::Home => 122,
        Key::End => 123,
        Key::PageUp => 92,
        Key::PageDown => 93,
        Key::Escape => 111,
        Key::Copy => 278,
        Key::Cut => 277,
        Key::Paste => 279,
        Key::SelectAll => return (29, CONTROL),
        Key::Undo => return (54, CONTROL),
    };
    (code, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_touch_is_placed_in_the_picture() {
        let act = Act::Touch {
            phase: TouchPhase::Down,
            x: 0.5,
            y: 0.25,
            finger: 1,
        };
        let expected = [
            &[2, 0][..],
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[0, 0, 1, 14, 0, 0, 1, 44],
            &[2, 28, 4, 176],
            &[255, 255],
            &[0; 8],
        ]
        .concat();
        assert_eq!(messages(&act, (540, 1200)), [expected]);
    }

    #[test]
    fn letters_no_keyboard_has_are_pasted() {
        let typed = |text: &str| messages(&Act::Text(text.to_owned()), (1, 1));
        assert_eq!(typed("a b"), [[&[1, 0, 0, 0, 3][..], b"a b"].concat()]);
        assert_eq!(typed(&"x".repeat(301)).len(), 2);
        let pasted = typed("ä");
        assert_eq!(
            pasted,
            [[
                &[9, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2][..],
                "ä".as_bytes()
            ]
            .concat()]
        );
    }

    #[test]
    fn a_wheel_scrolls_down_with_negative_numbers() {
        let act = Act::Scroll {
            x: 0.0,
            y: 0.0,
            delta_x: 0.0,
            delta_y: 48.0,
        };
        let message = messages(&act, (100, 100)).concat();
        assert_eq!(message.len(), 21);
        assert_eq!(message.get(13..17), Some(&[0, 0, 0x80, 0x01][..]));
    }
}
