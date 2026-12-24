//! The messages of a device's screen, a WebSocket at [`PATH`]. Binary messages are JPEG pictures;
//! the viewer answers each with [`FromViewer::Ack`], an empty one too, which only times the link.

use serde::{Deserialize, Serialize};

pub const PATH: &str = "/api/device-stream";

/// There is no such device, or devices are switched off: do not connect again.
pub const CLOSE_GONE: u16 = 4404;
/// It shows nothing now, such as a phone that is not connected; the reason is in the close frame.
pub const CLOSE_UNAVAILABLE: u16 = 4500;

pub const MAX_PICTURE: u32 = 4096;

/// What a viewer asks for when it connects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub device_id: String,
    pub size: Size,
    pub paused: bool,
}

/// The largest picture a viewer has a use for, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    /// Small enough to be drawn and large enough to be seen.
    #[must_use]
    pub fn limited(self) -> Self {
        Self {
            width: self.width.clamp(16, MAX_PICTURE),
            height: self.height.clamp(16, MAX_PICTURE),
        }
    }
}

impl Open {
    /// Path and query of the WebSocket.
    #[must_use]
    pub fn path(&self) -> String {
        format!(
            "{PATH}/ws?{}&width={}&height={}&paused={}",
            device_query(&self.device_id),
            self.size.width,
            self.size.height,
            self.paused
        )
    }

    #[must_use]
    pub fn parse(query: &str) -> Option<Self> {
        let number = |name| find(query, name)?.parse().ok();
        Some(Self {
            device_id: device(query)?,
            size: Size {
                width: number("width").unwrap_or(720),
                height: number("height").unwrap_or(1600),
            }
            .limited(),
            paused: find(query, "paused").as_deref() == Some("true"),
        })
    }
}

/// Path and query of a PNG picture of the screen as it is now.
#[must_use]
pub fn screenshot_path(device_id: &str) -> String {
    format!("{PATH}/screenshot?{}", device_query(device_id))
}

/// The device of [`Open::path`] and [`screenshot_path`].
#[must_use]
pub fn device(query: &str) -> Option<String> {
    find(query, "deviceId").filter(|id| !id.is_empty())
}

fn device_query(id: &str) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_pair("deviceId", id)
        .finish()
}

fn find(query: &str, wanted: &str) -> Option<String> {
    url::form_urlencoded::parse(query.as_bytes())
        .find_map(|(name, value)| (name == wanted).then(|| value.into_owned()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FromServer {
    /// The pictures pause and come back by themselves, such as while a phone is locked out.
    Waiting { message: String },
    /// Of a newer server.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    /// The finger left without a tap, such as when the window lost the mouse.
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Button {
    Home,
    Back,
    Recents,
    /// Turns the screen on or off.
    Power,
    VolumeUp,
    VolumeDown,
}

/// Keys that write nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Key {
    Enter,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Escape,
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
}

/// Positions are parts of the screen as it is turned now: 0 is left and top, 1 right and bottom.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FromViewer {
    /// The last picture was drawn.
    Ack,
    /// Nobody sees the pictures.
    Pause,
    Resume,
    Size(Size),
    Touch {
        phase: TouchPhase,
        x: f64,
        y: f64,
        /// Which finger, from 0.
        #[serde(default)]
        finger: u8,
    },
    /// In lines of a list, down and right positive.
    Scroll {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
    },
    Button {
        button: Button,
    },
    Key {
        key: Key,
        #[serde(default)]
        shift: bool,
    },
    Text {
        text: String,
    },
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_read_back() {
        let open = Open {
            device_id: "Pixel 9&x=1".to_owned(),
            size: Size {
                width: 540,
                height: 1200,
            },
            paused: true,
        };
        let path = open.path();
        assert_eq!(Open::parse(path.split_once('?').unwrap().1), Some(open));
        assert_eq!(Open::parse("width=5"), None);
        let odd = Open::parse("deviceId=a&width=99999&height=-1").unwrap();
        assert_eq!((odd.size.width, odd.size.height), (MAX_PICTURE, 1600));
        let path = screenshot_path("a b");
        assert_eq!(
            device(path.split_once('?').unwrap().1),
            Some("a b".to_owned())
        );
    }

    #[test]
    fn messages_are_small_and_known() {
        for (text, message) in [
            (r#"{"type":"ack"}"#, FromViewer::Ack),
            (
                r#"{"type":"touch","phase":"down","x":0.5,"y":0.25,"finger":0}"#,
                FromViewer::Touch {
                    phase: TouchPhase::Down,
                    x: 0.5,
                    y: 0.25,
                    finger: 0,
                },
            ),
            (
                r#"{"type":"size","width":540,"height":1200}"#,
                FromViewer::Size(Size {
                    width: 540,
                    height: 1200,
                }),
            ),
            (
                r#"{"type":"key","key":"selectAll","shift":false}"#,
                FromViewer::Key {
                    key: Key::SelectAll,
                    shift: false,
                },
            ),
        ] {
            assert_eq!(serde_json::from_str::<FromViewer>(text).unwrap(), message);
            assert_eq!(serde_json::to_string(&message).unwrap(), text);
        }
        let later: FromServer = serde_json::from_str(r#"{"type":"later","x":1}"#).unwrap();
        assert_eq!(later, FromServer::Unknown);
    }
}
