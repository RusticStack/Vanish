//! What the user's hand does over a device's screen, as the messages the server gets. No window
//! and no connection here.

use vanish_device_wire::{FromViewer, Key, TouchPhase};

use crate::preview::{KeyPress, Point, Shown};

/// Longer texts are cut: a message has room for one megabyte.
const LONGEST_TEXT: usize = 100_000;

/// The place on the screen as a part of its width and height.
fn part(shown: &Shown, at: Point, clamp: bool) -> Option<Point> {
    let place = shown.on_page(at, clamp)?;
    Some(Point {
        x: place.x / shown.page.0,
        y: place.y / shown.page.1,
    })
}

/// The fingers on the screen, so that all are lifted when the view loses the user. The mouse is
/// finger 0.
#[derive(Debug, Default)]
pub struct Fingers {
    down: Vec<(u8, Point)>,
}

impl Fingers {
    #[must_use]
    pub fn any(&self) -> bool {
        !self.down.is_empty()
    }

    /// A finger comes down on the screen; beside it nothing happens.
    pub fn down(&mut self, shown: &Shown, at: Point, finger: u8) -> Option<FromViewer> {
        let at = part(shown, at, false)?;
        self.down.retain(|(held, _)| *held != finger);
        self.down.push((finger, at));
        Some(touch(TouchPhase::Down, at, finger))
    }

    /// It moves. Outside the screen it goes along the edge, as a swipe from the edge needs it.
    pub fn moved(&mut self, shown: &Shown, at: Point, finger: u8) -> Option<FromViewer> {
        let at = part(shown, at, true)?;
        let held = self.down.iter_mut().find(|(held, _)| *held == finger)?;
        if held.1 == at {
            return None;
        }
        held.1 = at;
        Some(touch(TouchPhase::Move, at, finger))
    }

    pub fn up(&mut self, shown: &Shown, at: Point, finger: u8) -> Option<FromViewer> {
        let index = self.down.iter().position(|(held, _)| *held == finger)?;
        let (_, last) = self.down.remove(index);
        let at = part(shown, at, true).unwrap_or(last);
        Some(touch(TouchPhase::Up, at, finger))
    }

    /// Lifts every finger without a tap.
    pub fn release(&mut self) -> Vec<FromViewer> {
        let lift = |(finger, at)| touch(TouchPhase::Cancel, at, finger);
        self.down.drain(..).map(lift).collect()
    }
}

fn touch(phase: TouchPhase, at: Point, finger: u8) -> FromViewer {
    FromViewer::Touch {
        phase,
        x: at.x,
        y: at.y,
        finger,
    }
}

/// The wheel turned by so many lines; positive ones show what is below or to the right.
#[must_use]
pub fn scroll(shown: &Shown, at: Point, lines: Point) -> Option<FromViewer> {
    let at = part(shown, at, false)?;
    Some(FromViewer::Scroll {
        x: at.x,
        y: at.y,
        delta_x: lines.x,
        delta_y: lines.y,
    })
}

/// A key that writes nothing. Those that write come as text.
#[must_use]
pub fn key(press: &KeyPress) -> Option<FromViewer> {
    let held = press.modifiers;
    let key = if held.control || held.meta {
        match press.key.to_ascii_lowercase().as_str() {
            "a" => Key::SelectAll,
            "c" => Key::Copy,
            "x" => Key::Cut,
            "z" => Key::Undo,
            _ => return None,
        }
    } else {
        match press.key.as_str() {
            "Enter" => Key::Enter,
            "Tab" => Key::Tab,
            "Backspace" => Key::Backspace,
            "Delete" => Key::Delete,
            "ArrowLeft" => Key::Left,
            "ArrowRight" => Key::Right,
            "ArrowUp" => Key::Up,
            "ArrowDown" => Key::Down,
            "Home" => Key::Home,
            "End" => Key::End,
            "PageUp" => Key::PageUp,
            "PageDown" => Key::PageDown,
            "Escape" => Key::Escape,
            _ => return None,
        }
    };
    Some(FromViewer::Key {
        key,
        shift: held.shift,
    })
}

/// Puts a message behind those that wait. Moves of a finger, turns of the wheel and typed text that
/// wait together become one.
pub(super) fn queue(waiting: &mut std::collections::VecDeque<FromViewer>, mut message: FromViewer) {
    if let FromViewer::Text { text } = &mut message
        && let Some((end, _)) = text.char_indices().nth(LONGEST_TEXT)
    {
        text.truncate(end);
    }
    match (waiting.back_mut(), &message) {
        (
            Some(
                last @ FromViewer::Touch {
                    phase: TouchPhase::Move,
                    ..
                },
            ),
            FromViewer::Touch {
                phase: TouchPhase::Move,
                finger,
                ..
            },
        ) if matches!(&*last, FromViewer::Touch { finger: held, .. } if held == finger) => {
            *last = message;
        }
        (
            Some(FromViewer::Scroll {
                x,
                y,
                delta_x,
                delta_y,
            }),
            FromViewer::Scroll {
                x: new_x,
                y: new_y,
                delta_x: more_x,
                delta_y: more_y,
            },
        ) => {
            (*x, *y) = (*new_x, *new_y);
            *delta_x += more_x;
            *delta_y += more_y;
        }
        (Some(FromViewer::Text { text }), FromViewer::Text { text: more })
            if text.len() + more.len() < LONGEST_TEXT =>
        {
            text.push_str(more);
        }
        _ => waiting.push_back(message),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::preview::Modifiers;

    /// A screen of 100 by 200 in the middle of a view of 200 by 200.
    const SHOWN: Shown = Shown {
        view: (200.0, 200.0),
        page: (540.0, 1080.0),
    };

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn a_finger_starts_on_the_screen_and_may_leave_it() {
        let mut fingers = Fingers::default();
        assert_eq!(fingers.down(&SHOWN, at(20.0, 100.0), 0), None);
        assert_eq!(fingers.moved(&SHOWN, at(100.0, 100.0), 0), None);
        let down = fingers.down(&SHOWN, at(100.0, 50.0), 0);
        assert_eq!(down, Some(touch(TouchPhase::Down, at(0.5, 0.25), 0)));
        let moved = fingers.moved(&SHOWN, at(500.0, 100.0), 0);
        assert_eq!(moved, Some(touch(TouchPhase::Move, at(1.0, 0.5), 0)));
        assert_eq!(fingers.moved(&SHOWN, at(600.0, 100.0), 0), None);
        let up = fingers.up(&SHOWN, at(150.0, 200.0), 0);
        assert_eq!(up, Some(touch(TouchPhase::Up, at(1.0, 1.0), 0)));
        assert_eq!(fingers.up(&SHOWN, at(150.0, 200.0), 0), None);

        fingers.down(&SHOWN, at(100.0, 100.0), 0);
        fingers.down(&SHOWN, at(75.0, 100.0), 1);
        assert_eq!(fingers.release().len(), 2);
        assert!(!fingers.any());
    }

    #[test]
    fn keys_that_write_are_left_to_the_text() {
        let press = |key: &str, control, shift| {
            key_name(super::key(&KeyPress {
                key: key.to_owned(),
                code: String::new(),
                modifiers: Modifiers {
                    control,
                    shift,
                    ..Modifiers::default()
                },
            }))
        };
        assert_eq!(press("ArrowLeft", false, true), Some((Key::Left, true)));
        assert_eq!(press("A", true, false), Some((Key::SelectAll, false)));
        assert_eq!(press("a", false, false), None);
        assert_eq!(press(" ", false, false), None);
        assert_eq!(press("v", true, false), None);
        assert_eq!(press("Shift", false, true), None);
    }

    fn key_name(message: Option<FromViewer>) -> Option<(Key, bool)> {
        match message? {
            FromViewer::Key { key, shift } => Some((key, shift)),
            _ => None,
        }
    }

    #[test]
    fn what_waits_together_goes_as_one() {
        let mut waiting = VecDeque::new();
        let moved = |x, finger| touch(TouchPhase::Move, at(x, 0.0), finger);
        let text = |text: &str| FromViewer::Text {
            text: text.to_owned(),
        };
        let turned = |y| scroll(&SHOWN, at(100.0, 100.0), at(0.0, y)).unwrap();
        for message in [
            touch(TouchPhase::Down, at(0.0, 0.0), 0),
            moved(0.1, 0),
            moved(0.2, 0),
            moved(0.2, 1),
            text("a"),
            text("b"),
            turned(1.0),
            turned(2.5),
        ] {
            queue(&mut waiting, message);
        }
        assert_eq!(
            Vec::from(waiting),
            [
                touch(TouchPhase::Down, at(0.0, 0.0), 0),
                moved(0.2, 0),
                moved(0.2, 1),
                text("ab"),
                turned(3.5),
            ]
        );
    }
}
