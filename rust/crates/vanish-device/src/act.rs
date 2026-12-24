use vanish_device_wire::{Button, FromViewer, Key, TouchPhase};

/// Something done to a device. Positions are parts of the screen as it is turned now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Act {
    Touch {
        phase: TouchPhase,
        x: f64,
        y: f64,
        finger: u8,
    },
    /// In lines of a list, down and right positive.
    Scroll {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
    },
    Button(Button),
    Key {
        key: Key,
        shift: bool,
    },
    Text(String),
}

/// Fingers that devices take at the same time.
const FINGERS: u8 = 10;
/// Beyond about eight letters Android forgets or mixes up what a keyboard sends at once.
const TYPED: usize = 6;

/// Whether the device's keyboard types this text. It has only these letters; anything else and what
/// is longer is pasted.
pub(crate) fn is_typed(text: &str) -> bool {
    text.len() <= TYPED && text.bytes().all(|byte| matches!(byte, b' '..=b'~'))
}

impl Act {
    /// What a viewer did, or nothing for its other messages and for positions that are none.
    pub(crate) fn of(message: FromViewer) -> Option<Self> {
        let part = |value: f64| value.is_finite().then(|| value.clamp(0.0, 1.0));
        Some(match message {
            FromViewer::Touch {
                phase,
                x,
                y,
                finger,
            } => Self::Touch {
                phase,
                x: part(x)?,
                y: part(y)?,
                finger: Some(finger).filter(|finger| *finger < FINGERS)?,
            },
            FromViewer::Scroll {
                x,
                y,
                delta_x,
                delta_y,
            } if delta_x.is_finite() && delta_y.is_finite() => Self::Scroll {
                x: part(x)?,
                y: part(y)?,
                delta_x,
                delta_y,
            },
            FromViewer::Button { button } => Self::Button(button),
            FromViewer::Key { key, shift } => Self::Key { key, shift },
            FromViewer::Text { text } if !text.is_empty() => Self::Text(text),
            _ => return None,
        })
    }

    /// Whether `later` now does what this one would have done as well: of a movement only where it
    /// got to counts, and text goes along with the text after it.
    pub(crate) fn goes_into(&self, later: &mut Self) -> bool {
        match (self, later) {
            (
                Self::Touch {
                    phase: TouchPhase::Move,
                    finger,
                    ..
                },
                Self::Touch {
                    phase: TouchPhase::Move,
                    finger: other,
                    ..
                },
            ) => finger == other,
            (Self::Text(text), Self::Text(later)) => {
                later.insert_str(0, text);
                true
            }
            _ => false,
        }
    }
}
