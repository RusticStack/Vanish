//! What the user's hand does over a page, as the messages the page's browser gets. No window and
//! no connection here: a view says what happened, and gets back what to send.

use std::time::{Duration, Instant};

use vanish_preview_wire::stream::{FromViewer, KeyAction, MouseAction, MouseButton};

const MULTI_CLICK: Duration = Duration::from_millis(500);
const MULTI_CLICK_SLOP: f64 = 4.0;

/// The keys held with another, or with the mouse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub alt: bool,
    pub control: bool,
    pub meta: bool,
    pub shift: bool,
}

impl Modifiers {
    fn bits(self) -> u8 {
        u8::from(self.alt)
            | u8::from(self.control) << 1
            | u8::from(self.meta) << 2
            | u8::from(self.shift) << 3
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

impl Button {
    const ALL: [Self; 3] = [Self::Left, Self::Right, Self::Middle];

    fn bit(self) -> u8 {
        match self {
            Self::Left => 1,
            Self::Right => 2,
            Self::Middle => 4,
        }
    }

    fn wire(self) -> MouseButton {
        match self {
            Self::Left => MouseButton::Left,
            Self::Middle => MouseButton::Middle,
            Self::Right => MouseButton::Right,
        }
    }
}

/// A place, in points of the view or in CSS pixels of the page.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// Where the page is drawn in its view: as large as fits, in the middle.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Shown {
    /// The view, in points.
    pub view: (f64, f64),
    /// The page, in CSS pixels.
    pub page: (f64, f64),
}

impl Shown {
    /// The page's rectangle in the view: left, top, width and height.
    #[must_use]
    pub fn frame(&self) -> Option<(f64, f64, f64, f64)> {
        let (view, page) = (self.view, self.page);
        if !(view.0 > 0.0 && view.1 > 0.0 && page.0 > 0.0 && page.1 > 0.0) {
            return None;
        }
        let fit = (view.0 / page.0).min(view.1 / page.1);
        let (width, height) = (page.0 * fit, page.1 * fit);
        Some((
            (view.0 - width) / 2.0,
            (view.1 - height) / 2.0,
            width,
            height,
        ))
    }

    /// The place on the page under a place of the view. Beside the page there is none, unless
    /// `clamp` takes the nearest: a drag goes on outside.
    #[must_use]
    pub fn on_page(&self, at: Point, clamp: bool) -> Option<Point> {
        let (left, top, width, height) = self.frame()?;
        let x = (at.x - left) * self.page.0 / width;
        let y = (at.y - top) * self.page.1 / height;
        let inside = (0.0..=self.page.0).contains(&x) && (0.0..=self.page.1).contains(&y);
        (inside || clamp).then(|| Point {
            x: x.clamp(0.0, self.page.0),
            y: y.clamp(0.0, self.page.1),
        })
    }

    /// The place in the view where a place of the page is drawn.
    #[must_use]
    pub fn in_view(&self, at: Point) -> Option<Point> {
        let (left, top, width, height) = self.frame()?;
        Some(Point {
            x: left + at.x * width / self.page.0,
            y: top + at.y * height / self.page.1,
        })
    }
}

/// A key as the DOM names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPress {
    pub key: String,
    pub code: String,
    pub modifiers: Modifiers,
}

/// A key the page believes to be down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldKey {
    key: String,
    code: String,
}

#[derive(Debug, Clone, Copy)]
struct Click {
    button: Button,
    at: Instant,
    place: Point,
    count: u8,
}

/// The mouse and the keyboard over one page: which buttons and keys are down, so that all are let
/// go when the page loses the user.
#[derive(Debug, Default)]
pub struct Hand {
    buttons: u8,
    last_click: Option<Click>,
    /// The last place on the page.
    place: Point,
    keys: Vec<HeldKey>,
}

impl Hand {
    /// Whether a button is down.
    #[must_use]
    pub fn presses(&self) -> bool {
        self.buttons != 0
    }

    fn mouse(
        &self,
        action: MouseAction,
        button: Option<Button>,
        clicks: u8,
        modifiers: Modifiers,
    ) -> FromViewer {
        FromViewer::Mouse {
            action,
            x: self.place.x,
            y: self.place.y,
            button: button.map_or(MouseButton::None, Button::wire),
            buttons: self.buttons,
            click_count: Some(clicks),
            modifiers: modifiers.bits(),
        }
    }

    fn clicks(&self, button: Button) -> u8 {
        self.last_click
            .filter(|click| click.button == button)
            .map_or(1, |click| click.count)
    }

    /// A button went down. `at` is the place in the view, by which repeated clicks are told.
    pub fn down(
        &mut self,
        button: Button,
        at: Point,
        page: Point,
        modifiers: Modifiers,
        now: Instant,
    ) -> FromViewer {
        let again = self.last_click.filter(|last| {
            last.button == button
                && now.saturating_duration_since(last.at) < MULTI_CLICK
                && (at.x - last.place.x).hypot(at.y - last.place.y) < MULTI_CLICK_SLOP
        });
        let count = again.map_or(1, |last| last.count.saturating_add(1));
        self.last_click = Some(Click {
            button,
            at: now,
            place: at,
            count,
        });
        self.place = page;
        self.buttons |= button.bit();
        self.mouse(MouseAction::Down, Some(button), count, modifiers)
    }

    /// The mouse moved.
    pub fn moved(&mut self, page: Point, modifiers: Modifiers) -> FromViewer {
        self.place = page;
        let held = Button::ALL
            .into_iter()
            .find(|button| self.buttons & button.bit() != 0);
        self.mouse(MouseAction::Move, held, 0, modifiers)
    }

    /// A button came up; nothing when the page did not know it was down.
    pub fn up(&mut self, button: Button, page: Point, modifiers: Modifiers) -> Option<FromViewer> {
        if self.buttons & button.bit() == 0 {
            return None;
        }
        self.buttons &= !button.bit();
        self.place = page;
        Some(self.mouse(
            MouseAction::Up,
            Some(button),
            self.clicks(button),
            modifiers,
        ))
    }

    /// The wheel turned. Deltas are pixels; positive ones show what is below or to the right.
    #[must_use]
    pub fn wheel(page: Point, delta: Point, modifiers: Modifiers) -> FromViewer {
        FromViewer::Wheel {
            x: page.x,
            y: page.y,
            delta_x: delta.x,
            delta_y: delta.y,
            modifiers: modifiers.bits(),
        }
    }

    /// A key went down. A key that types carries its text; Enter breaks lines as a return does.
    pub fn key_down(&mut self, press: KeyPress) -> FromViewer {
        let shortcut = press.modifiers.control || press.modifiers.meta;
        let mut letters = press.key.chars();
        let typed = letters.next().is_some() && letters.next().is_none();
        let text = match press.key.as_str() {
            _ if shortcut => None,
            "Enter" => Some("\r".to_owned()),
            key if typed => Some(key.to_owned()),
            _ => None,
        };
        let held = HeldKey {
            key: press.key.clone(),
            code: press.code.clone(),
        };
        if !self.keys.iter().any(|key| key.id() == held.id()) {
            self.keys.push(held);
        }
        key_message(KeyAction::Down, press, text)
    }

    /// A character came whose key was not heard going down, as Windows has it for keys that type;
    /// the key is heard coming up. Pages listen for keys, and Space presses their buttons. What an
    /// input method writes stays text.
    pub fn typed(&mut self, text: String) -> FromViewer {
        let mut letters = text.chars();
        let code = match (letters.next(), letters.next()) {
            (Some(' '), None) => "Space".to_owned(),
            // Where these keys are on most keyboards.
            (Some(letter @ ('a'..='z' | 'A'..='Z')), None) => {
                format!("Key{}", letter.to_ascii_uppercase())
            }
            (Some(digit @ '0'..='9'), None) => format!("Digit{digit}"),
            (Some(letter), None) if letter.is_ascii_graphic() => String::new(),
            _ => return FromViewer::Text { text },
        };
        let modifiers = Modifiers {
            shift: self.keys.iter().any(|held| held.key == "Shift"),
            ..Modifiers::default()
        };
        self.key_down(KeyPress {
            key: text,
            code,
            modifiers,
        })
    }

    /// A key came up.
    pub fn key_up(&mut self, press: KeyPress) -> FromViewer {
        let id = if press.code.is_empty() {
            &press.key
        } else {
            &press.code
        };
        // Shift may have come up before the letter, and a typed one has another key's place.
        self.keys
            .retain(|held| held.id() != id && !held.key.eq_ignore_ascii_case(&press.key));
        key_message(KeyAction::Up, press, None)
    }

    /// Lets go of every key: the page lost the keyboard.
    pub fn release_keys(&mut self) -> Vec<FromViewer> {
        let up = |held: HeldKey| {
            let press = KeyPress {
                key: held.key,
                code: held.code,
                modifiers: Modifiers::default(),
            };
            key_message(KeyAction::Up, press, None)
        };
        std::mem::take(&mut self.keys).into_iter().map(up).collect()
    }

    /// Lets go of everything: the page is no longer seen.
    pub fn release(&mut self) -> Vec<FromViewer> {
        let mut messages: Vec<FromViewer> = Button::ALL
            .into_iter()
            .filter_map(|button| self.up(button, self.place, Modifiers::default()))
            .collect();
        messages.extend(self.release_keys());
        messages
    }

    /// Somebody else has the page now: what was down there is theirs.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

impl HeldKey {
    /// The key on the keyboard, whatever it types with other keys down.
    fn id(&self) -> &String {
        if self.code.is_empty() {
            &self.key
        } else {
            &self.code
        }
    }
}

fn key_message(action: KeyAction, press: KeyPress, text: Option<String>) -> FromViewer {
    FromViewer::Key {
        action,
        key_code: key_code(&press.key, &press.code),
        key: press.key,
        code: press.code,
        text,
        modifiers: press.modifiers.bits(),
    }
}

/// The number of a key as Windows has it (`keyCode` of the DOM), by which Chromium knows the keys
/// that edit and move.
fn key_code(key: &str, code: &str) -> Option<u32> {
    if let Some(letter) = code.strip_prefix("Key").filter(|rest| rest.len() == 1) {
        // The layout decides what the key is; the place only when it types no letter.
        let typed = key.chars().next().filter(|_| key.len() == 1);
        let letter = typed
            .filter(char::is_ascii_alphabetic)
            .or_else(|| letter.chars().next())?;
        return Some(u32::from(letter.to_ascii_uppercase()));
    }
    if let Some(digit) = code.strip_prefix("Digit").filter(|rest| rest.len() == 1) {
        return digit.chars().next().map(u32::from);
    }
    if let Some(digit) = code
        .strip_prefix("Numpad")
        .and_then(|rest| rest.parse::<u32>().ok())
        .filter(|digit| *digit < 10 && key.len() == 1)
    {
        return Some(96 + digit);
    }
    if let Some(number) = key
        .strip_prefix('F')
        .and_then(|rest| rest.parse::<u32>().ok())
        .filter(|number| (1..=24).contains(number))
    {
        return Some(111 + number);
    }
    let number = match key {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" => 13,
        "Shift" => 16,
        "Control" => 17,
        "Alt" => 18,
        "Pause" => 19,
        "CapsLock" => 20,
        "Escape" => 27,
        " " => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "PrintScreen" => 44,
        "Insert" => 45,
        "Delete" => 46,
        "Meta" => 91,
        "ContextMenu" => 93,
        "NumLock" => 144,
        "ScrollLock" => 145,
        _ => match code {
            "NumpadMultiply" => 106,
            "NumpadAdd" => 107,
            "NumpadSubtract" => 109,
            "NumpadDecimal" => 110,
            "NumpadDivide" => 111,
            "Semicolon" => 186,
            "Equal" => 187,
            "Comma" => 188,
            "Minus" => 189,
            "Period" => 190,
            "Slash" => 191,
            "Backquote" => 192,
            "BracketLeft" => 219,
            "Backslash" => 220,
            "BracketRight" => 221,
            "Quote" => 222,
            "IntlBackslash" => 226,
            _ => return None,
        },
    };
    Some(number)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PLAIN: Modifiers = Modifiers {
        alt: false,
        control: false,
        meta: false,
        shift: false,
    };

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn sent(message: &FromViewer) -> serde_json::Value {
        serde_json::to_value(message).unwrap()
    }

    #[test]
    fn a_page_is_drawn_in_the_middle_and_hit_where_it_is_drawn() {
        let shown = Shown {
            view: (400.0, 400.0),
            page: (800.0, 400.0),
        };
        assert_eq!(shown.frame(), Some((0.0, 100.0, 400.0, 200.0)));
        assert_eq!(
            shown.on_page(at(200.0, 200.0), false),
            Some(at(400.0, 200.0))
        );
        assert_eq!(shown.on_page(at(200.0, 50.0), false), None);
        assert_eq!(shown.on_page(at(200.0, 50.0), true), Some(at(400.0, 0.0)));
        assert_eq!(shown.in_view(at(400.0, 200.0)), Some(at(200.0, 200.0)));
        assert_eq!(Shown::default().frame(), None);
    }

    #[test]
    fn clicks_in_one_place_count_up() {
        let mut hand = Hand::default();
        let start = Instant::now();
        let mut click = |place: Point, after: u64| {
            let now = start + Duration::from_millis(after);
            let down = hand.down(Button::Left, place, at(1.0, 2.0), PLAIN, now);
            let up = hand.up(Button::Left, at(1.0, 2.0), PLAIN).unwrap();
            assert_eq!(sent(&down)["clickCount"], sent(&up)["clickCount"]);
            sent(&down)["clickCount"].as_u64()
        };
        assert_eq!(click(at(10.0, 10.0), 0), Some(1));
        assert_eq!(click(at(11.0, 10.0), 200), Some(2));
        assert_eq!(click(at(11.0, 10.0), 400), Some(3));
        assert_eq!(click(at(30.0, 10.0), 500), Some(1));
        assert_eq!(click(at(30.0, 10.0), 1200), Some(1));
    }

    #[test]
    fn a_drag_says_which_button_is_down() {
        let mut hand = Hand::default();
        hand.down(
            Button::Right,
            at(0.0, 0.0),
            at(5.0, 5.0),
            PLAIN,
            Instant::now(),
        );
        assert_eq!(
            sent(&hand.moved(at(6.0, 7.0), PLAIN)),
            json!({
                "type": "mouse", "action": "move", "x": 6.0, "y": 7.0, "button": "right",
                "buttons": 2, "clickCount": 0, "modifiers": 0
            })
        );
        assert_eq!(hand.up(Button::Left, at(6.0, 7.0), PLAIN), None);
        assert!(hand.presses());
    }

    #[test]
    fn keys_are_named_as_the_dom_names_them() {
        let mut hand = Hand::default();
        let mut press = |key: &str, code: &str, modifiers| {
            sent(&hand.key_down(KeyPress {
                key: key.to_owned(),
                code: code.to_owned(),
                modifiers,
            }))
        };
        assert_eq!(
            press("Enter", "Enter", PLAIN),
            json!({
                "type": "key", "action": "down", "key": "Enter", "code": "Enter",
                "text": "\r", "modifiers": 0, "keyCode": 13
            })
        );
        let typed = press("ä", "Quote", PLAIN);
        assert_eq!(
            (&typed["text"], &typed["keyCode"]),
            (&json!("ä"), &json!(222))
        );
        let control = Modifiers {
            control: true,
            ..PLAIN
        };
        let copied = press("c", "KeyC", control);
        assert_eq!(copied.get("text"), None);
        assert_eq!(
            (&copied["keyCode"], &copied["modifiers"]),
            (&json!(67), &json!(2))
        );
        assert_eq!(press("7", "Numpad7", PLAIN)["keyCode"], 103);
        assert_eq!(press("Home", "Numpad7", PLAIN)["keyCode"], 36);
        assert_eq!(press("F5", "F5", PLAIN)["keyCode"], 116);
        // On a French keyboard the key at Q types an A.
        assert_eq!(press("a", "KeyQ", PLAIN)["keyCode"], 65);
    }

    #[test]
    fn a_character_without_its_key_becomes_one() {
        let mut hand = Hand::default();
        let key = |key: &str, code: &str| KeyPress {
            key: key.to_owned(),
            code: code.to_owned(),
            modifiers: PLAIN,
        };
        hand.key_down(key("Shift", "ShiftLeft"));
        assert_eq!(
            sent(&hand.typed("W".to_owned())),
            json!({
                "type": "key", "action": "down", "key": "W", "code": "KeyW",
                "text": "W", "modifiers": 8, "keyCode": 87
            })
        );
        hand.key_up(key("Shift", "ShiftLeft"));
        // On a French keyboard it is another key that comes up.
        hand.key_up(key("w", "KeyZ"));
        let space = sent(&hand.typed(" ".to_owned()));
        assert_eq!(
            (&space["code"], &space["keyCode"], &space["modifiers"]),
            (&json!("Space"), &json!(32), &json!(0))
        );
        assert_eq!(hand.release_keys().len(), 1);
        for text in ["é", "世", "grain"] {
            let written = json!({ "type": "text", "text": text });
            assert_eq!(sent(&hand.typed(text.to_owned())), written);
        }
        assert!(hand.release_keys().is_empty());
    }

    #[test]
    fn everything_held_is_let_go() {
        let mut hand = Hand::default();
        hand.down(
            Button::Left,
            at(0.0, 0.0),
            at(3.0, 4.0),
            PLAIN,
            Instant::now(),
        );
        for _ in 0..3 {
            hand.key_down(KeyPress {
                key: "Shift".to_owned(),
                code: "ShiftLeft".to_owned(),
                modifiers: PLAIN,
            });
        }
        let released: Vec<_> = hand.release().iter().map(sent).collect();
        assert_eq!(released.len(), 2, "{released:?}");
        assert_eq!(
            (&released[0]["action"], &released[0]["buttons"]),
            (&json!("up"), &json!(0))
        );
        assert_eq!(
            (&released[1]["key"], &released[1]["action"]),
            (&json!("Shift"), &json!("up"))
        );
        assert!(hand.release().is_empty());
    }
}
