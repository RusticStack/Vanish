//! What keys, pastes and the mouse send to a program, as xterm sends them.

use super::screen::{Modes, MouseReports};

/// xterm's modifier parameter: 1 plus 1 for Shift, 2 for Alt, 4 for Control.
const MODIFIERS: [(&str, u8); 7] = [
    ("shift+", 2),
    ("alt+", 3),
    ("shift+alt+", 4),
    ("ctrl+", 5),
    ("ctrl+shift+", 6),
    ("ctrl+alt+", 7),
    ("ctrl+shift+alt+", 8),
];

/// What a key sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyBytes {
    Fixed(String),
    /// An arrow, Home or End: `ESC O x` while the program asks for it, `ESC [ x` otherwise.
    Cursor(char),
}

impl KeyBytes {
    #[must_use]
    pub fn encode(&self, modes: Modes) -> String {
        match self {
            Self::Fixed(text) => text.clone(),
            Self::Cursor(key) if modes.application_cursor => format!("\x1bO{key}"),
            Self::Cursor(key) => format!("\x1b[{key}"),
        }
    }
}

/// Every key that is not text, with what it sends. Ctrl+C and Ctrl+V are here too: whoever binds
/// them decides whether they copy and paste instead.
#[must_use]
pub fn bindings() -> Vec<(String, KeyBytes)> {
    let mut out = Vec::new();
    let mut fixed = |keys: &str, bytes: String| out.push((keys.to_owned(), KeyBytes::Fixed(bytes)));
    for (keys, bytes) in [
        ("enter", "\r"),
        // Agents read this as a new line in what is typed.
        ("shift+enter", "\x1b\r"),
        ("alt+enter", "\x1b\r"),
        ("backspace", "\x7f"),
        ("shift+backspace", "\x7f"),
        ("ctrl+backspace", "\x17"),
        ("alt+backspace", "\x1b\x7f"),
        ("tab", "\t"),
        ("shift+tab", "\x1b[Z"),
        ("escape", "\x1b"),
        ("insert", "\x1b[2~"),
        ("delete", "\x1b[3~"),
        ("pageup", "\x1b[5~"),
        ("pagedown", "\x1b[6~"),
        ("alt+left", "\x1bb"),
        ("alt+right", "\x1bf"),
        ("ctrl+space", "\0"),
        ("ctrl+[", "\x1b"),
        ("ctrl+\\", "\x1c"),
        ("ctrl+]", "\x1d"),
    ] {
        fixed(keys, bytes.to_owned());
    }
    for letter in 'a'..='z' {
        fixed(
            &format!("ctrl+{letter}"),
            char::from(letter as u8 - b'a' + 1).to_string(),
        );
        fixed(&format!("alt+{letter}"), format!("\x1b{letter}"));
    }
    // The shell's own: the last argument of the line before, the arguments as numbers.
    for key in "0123456789.,/-=;'".chars() {
        fixed(&format!("alt+{key}"), format!("\x1b{key}"));
    }
    for (index, key) in ["P", "Q", "R", "S"].into_iter().enumerate() {
        fixed(&format!("f{}", index + 1), format!("\x1bO{key}"));
        for (prefix, modifier) in MODIFIERS {
            fixed(
                &format!("{prefix}f{}", index + 1),
                format!("\x1b[1;{modifier}{key}"),
            );
        }
    }
    for (index, number) in [15, 17, 18, 19, 20, 21, 23, 24].into_iter().enumerate() {
        fixed(&format!("f{}", index + 5), format!("\x1b[{number}~"));
        for (prefix, modifier) in MODIFIERS {
            fixed(
                &format!("{prefix}f{}", index + 5),
                format!("\x1b[{number};{modifier}~"),
            );
        }
    }
    for (prefix, modifier) in MODIFIERS {
        for (key, number) in [("delete", 3), ("pageup", 5), ("pagedown", 6)] {
            fixed(
                &format!("{prefix}{key}"),
                format!("\x1b[{number};{modifier}~"),
            );
        }
    }
    let cursor = [
        ("up", 'A'),
        ("down", 'B'),
        ("right", 'C'),
        ("left", 'D'),
        ("home", 'H'),
        ("end", 'F'),
    ];
    for (key, letter) in cursor {
        for (prefix, modifier) in MODIFIERS {
            // Alt with left and right moves by words, above.
            if prefix != "alt+" || !matches!(key, "left" | "right") {
                out.push((
                    format!("{prefix}{key}"),
                    KeyBytes::Fixed(format!("\x1b[1;{modifier}{letter}")),
                ));
            }
        }
        out.push((key.to_owned(), KeyBytes::Cursor(letter)));
    }
    out
}

const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";

/// A paste as a program reads it: line breaks as Enter, inside bracketed paste's marks when it
/// asked for them. Marks in the text are dropped, so it cannot end the paste and run what follows.
#[must_use]
pub fn paste(text: &str, modes: Modes) -> String {
    let mut body = String::with_capacity(text.len() + PASTE_START.len() + PASTE_END.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                body.push('\r');
            }
            '\n' => body.push('\r'),
            c => body.push(c),
        }
        // Dropping one may join up another, so each is checked as it completes.
        if body.ends_with(PASTE_START) || body.ends_with(PASTE_END) {
            body.truncate(body.len() - PASTE_END.len());
        }
    }
    if modes.bracketed_paste {
        body.insert_str(0, PASTE_START);
        body.push_str(PASTE_END);
    }
    body
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    /// A move, with the button that is held.
    Move,
}

/// What happened with the mouse over a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseEvent {
    pub action: MouseAction,
    pub button: Option<MouseButton>,
    /// Cell on the screen, from 0.
    pub column: u16,
    pub row: u16,
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// The report of a mouse event, or none when the program does not want it. Every character is one
/// byte.
#[must_use]
pub fn mouse(event: MouseEvent, modes: Modes) -> Option<String> {
    let wanted = match (modes.mouse, event.action) {
        (MouseReports::None, _) => false,
        (_, MouseAction::Press | MouseAction::Release) | (MouseReports::Moves, _) => true,
        (MouseReports::Drags, MouseAction::Move) => event.button.is_some(),
        (MouseReports::Clicks, MouseAction::Move) => false,
    };
    if !wanted {
        return None;
    }
    let mut code: u8 = match event.button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Middle) => 1,
        Some(MouseButton::Right) => 2,
        Some(MouseButton::WheelUp) => 64,
        Some(MouseButton::WheelDown) => 65,
        None => 3,
    };
    if event.action == MouseAction::Move {
        code += 32;
    }
    if event.action == MouseAction::Release && !modes.sgr_mouse {
        code = 3;
    }
    code += u8::from(event.shift) * 4 + u8::from(event.alt) * 8 + u8::from(event.ctrl) * 16;
    if modes.sgr_mouse {
        let end = if event.action == MouseAction::Release {
            'm'
        } else {
            'M'
        };
        return Some(format!(
            "\x1b[<{code};{};{}{end}",
            event.column + 1,
            event.row + 1
        ));
    }
    // The old form has one byte per number.
    let number = |cell: u16| Some(char::from(u8::try_from(cell.checked_add(33)?).ok()?));
    let mut out = String::from("\x1b[M");
    out.push(char::from(code + 32));
    out.push(number(event.column)?);
    out.push(number(event.row)?);
    Some(out)
}

/// What `lines` turns of the wheel send to a program on the alternate screen that does not ask
/// for the mouse: arrows. None elsewhere.
#[must_use]
pub fn wheel_arrows(lines: i32, modes: Modes) -> Option<String> {
    if !modes.alternate_screen || !modes.alternate_scroll || modes.mouse != MouseReports::None {
        return None;
    }
    let key = KeyBytes::Cursor(if lines < 0 { 'A' } else { 'B' }).encode(modes);
    Some(key.repeat(lines.unsigned_abs().min(100) as usize))
}
