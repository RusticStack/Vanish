//! Keys as Playwright presses them on a US keyboard.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use serde_json::json;

use super::layout::LAYOUT;
use super::{Page, PageError};
use crate::cdp::Ignored;

const KEYPAD: u32 = 3;

pub(super) struct Definition {
    pub(super) code: &'static str,
    pub(super) key: &'static str,
    pub(super) key_code: u32,
    pub(super) key_code_without_location: u32,
    pub(super) shift_key: &'static str,
    pub(super) shift_key_code: u32,
    pub(super) text: &'static str,
    pub(super) location: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Modifier {
    Alt,
    Control,
    Meta,
    Shift,
}

impl Modifier {
    fn of(key: &str) -> Option<Self> {
        Some(match key {
            "Alt" => Self::Alt,
            "Control" => Self::Control,
            "Meta" => Self::Meta,
            "Shift" => Self::Shift,
            _ => return None,
        })
    }

    fn bit(self) -> u32 {
        match self {
            Self::Alt => 1,
            Self::Control => 2,
            Self::Meta => 4,
            Self::Shift => 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    code: &'static str,
    key: &'static str,
    key_code: u32,
    text: &'static str,
    location: u32,
}

#[derive(Clone, Copy)]
struct Shiftable {
    plain: Key,
    shifted: Option<Key>,
}

static KEYS: LazyLock<HashMap<&'static str, Shiftable>> = LazyLock::new(|| {
    let mut keys = HashMap::new();
    for definition in LAYOUT {
        let without_location = if definition.key_code_without_location == 0 {
            definition.key_code
        } else {
            definition.key_code_without_location
        };
        let plain = Key {
            code: definition.code,
            key: definition.key,
            key_code: without_location,
            text: if definition.key.chars().count() == 1 {
                definition.key
            } else {
                definition.text
            },
            location: definition.location,
        };
        let shifted = (!definition.shift_key.is_empty()).then_some(Key {
            key: definition.shift_key,
            text: definition.shift_key,
            key_code: if definition.shift_key_code == 0 {
                without_location
            } else {
                definition.shift_key_code
            },
            ..plain
        });
        let shiftable = Shiftable { plain, shifted };
        keys.insert(definition.code, shiftable);
        let only = Shiftable {
            plain,
            shifted: None,
        };
        let aliases: &[&str] = match definition.code {
            "ShiftLeft" => &["Shift"],
            "ControlLeft" => &["Control"],
            "AltLeft" => &["Alt"],
            "MetaLeft" => &["Meta"],
            "Enter" => &["\n", "\r"],
            _ => &[],
        };
        for alias in aliases {
            keys.insert(alias, only);
        }
        if definition.location != 0 {
            continue;
        }
        // A key named by its letter types that letter, with Shift too.
        if plain.key.chars().count() == 1 {
            keys.insert(plain.key, only);
        }
        if let Some(shifted) = shifted {
            keys.insert(
                shifted.key,
                Shiftable {
                    plain: shifted,
                    shifted: None,
                },
            );
        }
    }
    keys
});

/// The keys held down.
#[derive(Debug, Default)]
pub(crate) struct Held {
    modifiers: BTreeSet<Modifier>,
    keys: BTreeSet<&'static str>,
}

impl Held {
    pub(crate) fn mask(&self) -> u32 {
        self.modifiers.iter().map(|modifier| modifier.bit()).sum()
    }

    fn key(&self, name: &str) -> Result<Key, PageError> {
        let name = if name == "ControlOrMeta" {
            "Control"
        } else {
            name
        };
        let found = KEYS
            .get(name)
            .ok_or_else(|| PageError::Element(format!("Unknown key: \"{name}\"")))?;
        let shift = self.modifiers.contains(&Modifier::Shift);
        let key = found.shifted.filter(|_| shift).unwrap_or(found.plain);
        // With another modifier than Shift it is a shortcut, not a letter.
        if self.modifiers.iter().any(|held| *held != Modifier::Shift) {
            return Ok(Key { text: "", ..key });
        }
        Ok(key)
    }
}

/// See [`Page::keyboard`].
pub struct Keyboard<'a>(pub(super) &'a Page);

/// `Control+Shift+A` as its keys; a plus after a plus is a key.
fn split(keys: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut current = String::new();
    for letter in keys.chars() {
        if letter == '+' && !current.is_empty() {
            found.push(std::mem::take(&mut current));
        } else {
            current.push(letter);
        }
    }
    found.push(current);
    found
}

fn released(key: &Key, modifiers: u32) -> serde_json::Value {
    json!({
        "type": "keyUp",
        "modifiers": modifiers,
        "key": key.key,
        "windowsVirtualKeyCode": key.key_code,
        "code": key.code,
        "location": key.location,
        "isKeypad": key.location == KEYPAD,
    })
}

impl Keyboard<'_> {
    async fn down(&self, held: &mut Held, name: &str) -> Result<(), PageError> {
        let key = held.key(name)?;
        let repeat = !held.keys.insert(key.code);
        if let Some(modifier) = Modifier::of(key.key) {
            held.modifiers.insert(modifier);
        }
        self.0
            .session()
            .call::<Ignored>(
                "Input.dispatchKeyEvent",
                json!({
                    "type": if key.text.is_empty() { "rawKeyDown" } else { "keyDown" },
                    "modifiers": held.mask(),
                    "windowsVirtualKeyCode": key.key_code,
                    "code": key.code,
                    "commands": [],
                    "key": key.key,
                    "text": key.text,
                    "unmodifiedText": key.text,
                    "autoRepeat": repeat,
                    "location": key.location,
                    "isKeypad": key.location == KEYPAD,
                }),
            )
            .await?;
        Ok(())
    }

    async fn up(&self, held: &mut Held, name: &str) -> Result<(), PageError> {
        let key = held.key(name)?;
        if let Some(modifier) = Modifier::of(key.key) {
            held.modifiers.remove(&modifier);
        }
        held.keys.remove(key.code);
        self.0
            .session()
            .call::<Ignored>("Input.dispatchKeyEvent", released(&key, held.mask()))
            .await?;
        Ok(())
    }

    /// Lets go of all keys of a press that was given up. The page may be busy: nobody waits.
    pub(crate) async fn let_go(&self) {
        let held = std::mem::take(&mut self.0.0.input.lock().await.keyboard);
        for key in held.keys.iter().filter_map(|code| KEYS.get(code)) {
            self.0
                .session()
                .post("Input.dispatchKeyEvent", released(&key.plain, 0));
        }
    }

    /// Presses `Control+Shift+A` and the like.
    ///
    /// # Errors
    /// For a key no keyboard has.
    pub async fn press(&self, keys: &str) -> Result<(), PageError> {
        let mut input = self.0.0.input.lock().await;
        let input = &mut *input;
        let names = split(keys);
        // Escape ends a drag instead of reaching the page.
        if names.last().is_some_and(|key| key == "Escape") && input.cancel_drag(self.0).await? {
            return Ok(());
        }
        let held = &mut input.keyboard;
        for name in &names {
            held.key(name)?;
        }
        for name in &names {
            self.down(held, name).await?;
        }
        for name in names.iter().rev() {
            self.up(held, name).await?;
        }
        Ok(())
    }

    /// Types text key by key; what the keyboard does not have goes in as text.
    ///
    /// # Errors
    /// When the page is gone.
    pub async fn write(&self, text: &str) -> Result<(), PageError> {
        for letter in text.chars() {
            let mut buffer = [0; 4];
            let letter = &*letter.encode_utf8(&mut buffer);
            if KEYS.contains_key(letter) {
                self.press_letter(letter).await?;
            } else {
                self.insert(letter).await?;
            }
        }
        Ok(())
    }

    async fn press_letter(&self, letter: &str) -> Result<(), PageError> {
        let mut input = self.0.0.input.lock().await;
        self.down(&mut input.keyboard, letter).await?;
        self.up(&mut input.keyboard, letter).await
    }

    /// Puts text in as an input method does, without keys.
    ///
    /// # Errors
    /// When the page is gone.
    pub async fn insert(&self, text: &str) -> Result<(), PageError> {
        self.0
            .session()
            .call::<Ignored>("Input.insertText", json!({ "text": text }))
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Held, Modifier, split};

    #[test]
    fn combinations_are_split_at_their_pluses() {
        assert_eq!(split("Control+A"), ["Control", "A"]);
        assert_eq!(split("Control++"), ["Control", "+"]);
        assert_eq!(split("+"), ["+"]);
    }

    #[test]
    fn shift_changes_the_letter_and_control_takes_its_text() {
        let mut held = Held::default();
        assert_eq!(held.key("a").map(|key| key.text), Ok("a"));
        assert_eq!(
            held.key("A").map(|key| (key.text, key.key_code)),
            Ok(("A", 65))
        );
        held.modifiers.insert(Modifier::Shift);
        assert_eq!(held.key("Digit1").map(|key| key.key), Ok("!"));
        assert_eq!(
            held.key("Numpad7").map(|key| (key.key, key.key_code)),
            Ok(("7", 103))
        );
        held.modifiers.insert(Modifier::Control);
        assert_eq!(
            held.key("KeyA").map(|key| (key.key, key.text)),
            Ok(("A", ""))
        );
        assert_eq!(
            held.key("Nope").map_err(|error| error.to_string()).err(),
            Some("Unknown key: \"Nope\"".to_owned())
        );
    }
}
