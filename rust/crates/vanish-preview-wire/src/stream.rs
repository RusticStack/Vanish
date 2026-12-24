//! The messages of one tab's stream, a WebSocket at [`PATH`]. Binary messages are JPEG pictures;
//! the viewer answers each with [`FromViewer::Ack`], an empty one too, which only times the link.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use vanish_contracts::{
    ElementContextDetails, PreviewAnnotationContextRecordStyleChangeDetailsItem,
    PreviewStreamHostSetupNeed, PreviewViewportSetting,
};

use crate::address::encode_component;

pub const PATH: &str = "/api/preview-stream";

/// The tab does not exist (any more): do not connect again.
pub const CLOSE_GONE: u16 = 4404;
/// The computer lacks something; the message before says what.
pub const CLOSE_HOST_SETUP: u16 = 4503;
/// No browser now, such as while it is installed; the message before says why.
pub const CLOSE_UNAVAILABLE: u16 = 4500;
/// Connect again now: the page was replaced after a crash.
pub const CLOSE_RECONNECT: u16 = 1012;

pub const MAX_FRAME_WIDTH: u32 = 7680;
pub const MAX_FRAME_HEIGHT: u32 = 4320;

/// What a viewer asks for when it connects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub thread_id: String,
    pub tab_id: String,
    pub max_width: u32,
    pub max_height: u32,
    pub quality: u32,
    pub interactive: bool,
    pub paused: bool,
}

impl Open {
    /// Path and query of the WebSocket.
    #[must_use]
    pub fn path(&self) -> String {
        format!(
            "{PATH}/ws?threadId={}&tabId={}&maxWidth={}&maxHeight={}&quality={}&interactive={}&paused={}",
            encode_component(&self.thread_id),
            encode_component(&self.tab_id),
            self.max_width,
            self.max_height,
            self.quality,
            self.interactive,
            self.paused
        )
    }

    /// Reads the query of [`Open::path`]; none without a thread and a tab.
    #[must_use]
    pub fn parse(query: &str) -> Option<Self> {
        let mut open = Self {
            thread_id: String::new(),
            tab_id: String::new(),
            max_width: 1280,
            max_height: 800,
            quality: 70,
            interactive: true,
            paused: false,
        };
        let number = |text: &str, fallback: u32, max: u32| match text.parse::<f64>() {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Ok(value) if value.is_finite() && value > 0.0 => {
                (value.round().min(f64::from(max)) as u32).max(1)
            }
            _ => fallback,
        };
        for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
            match &*name {
                "threadId" => open.thread_id = value.into_owned(),
                "tabId" => open.tab_id = value.into_owned(),
                "maxWidth" => open.max_width = number(&value, 1280, MAX_FRAME_WIDTH),
                "maxHeight" => open.max_height = number(&value, 800, MAX_FRAME_HEIGHT),
                "quality" => open.quality = number(&value, 70, 100),
                "interactive" => open.interactive = value != "false",
                "paused" => open.paused = value == "true",
                _ => {}
            }
        }
        (!open.thread_id.is_empty() && !open.tab_id.is_empty()).then_some(open)
    }
}

/// Path and query of a file the page downloaded.
#[must_use]
pub fn download_path(thread: &str, tab: &str, id: &str) -> String {
    format!("{PATH}/download?{}", query(thread, tab, "id", id))
}

/// Path and query that take the files for a page's file chooser ([`crate::upload`]).
#[must_use]
pub fn upload_path(thread: &str, tab: &str, chooser: &str) -> String {
    format!("{PATH}/upload?{}", query(thread, tab, "chooser", chooser))
}

fn query(thread: &str, tab: &str, name: &str, value: &str) -> String {
    format!(
        "threadId={}&tabId={}&{name}={}",
        encode_component(thread),
        encode_component(tab),
        encode_component(value)
    )
}

/// The thread, the tab and the `name` of [`download_path`] or [`upload_path`].
#[must_use]
pub fn parse_query(query: &str, name: &str) -> Option<(String, String, String)> {
    let find = |wanted: &str| {
        url::form_urlencoded::parse(query.as_bytes())
            .find_map(|(key, value)| (key == wanted).then(|| value.into_owned()))
            .filter(|value| !value.is_empty())
    };
    Some((find("threadId")?, find("tabId")?, find(name)?))
}

/// Who may use the page now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Controller {
    Agent,
    You,
    AnotherViewer,
    Unclaimed,
}

/// A question of the page that waits for its answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dialog {
    pub dialog_id: String,
    /// alert, confirm, prompt, beforeunload or auth.
    pub r#type: String,
    pub message: String,
    pub default_value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_challenge_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectOption {
    pub label: String,
    pub disabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PointerPhase {
    Move,
    Click,
}

/// Where an agent points, in CSS pixels of the page.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pointer {
    pub phase: PointerPhase,
    pub x: f64,
    pub y: f64,
    pub sequence: u64,
}

/// A dropdown of the page, drawn by the viewer: the browser draws its own outside the page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectMenu {
    #[serde(default)]
    pub id: String,
    pub options: Vec<SelectOption>,
    pub selected_index: i64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What the mouse does on a page while its viewer writes a note about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteTool {
    /// A click marks an element, or takes its mark away; Shift keeps the others.
    Select,
    /// A drag marks the elements in it, or an empty region.
    Region,
    Draw,
    /// A click takes a mark away.
    Erase,
}

/// What a note marks so far.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteMarks {
    pub elements: u32,
    pub regions: u32,
    pub strokes: u32,
    /// The first marked element, as a style sheet would name it.
    pub first: Option<String>,
    /// Its style now, by property.
    pub style: BTreeMap<String, String>,
}

/// A finished note, without the words of its author. All but the counts is the page's word.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub page_url: String,
    pub page_title: Option<String>,
    pub elements: Vec<ElementContextDetails>,
    /// For `style_changes`, one for each element.
    pub element_ids: Vec<String>,
    pub regions: u32,
    pub strokes: u32,
    pub style_changes: Vec<PreviewAnnotationContextRecordStyleChangeDetailsItem>,
    /// The part of the page with the marks, a PNG picture in base64.
    pub picture: Option<String>,
}

/// What a viewer's search found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// Empty when nothing is searched for any more, or the page is another one.
    pub query: String,
    pub count: u32,
    /// Which of them is shown, from 1; 0 when there is none.
    pub at: u32,
    /// There are more than were counted.
    pub more: bool,
}

/// What is where the viewer clicked with the right button, unless the page kept that click.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    /// Where a link there leads. The page's word, but nothing else than http, https, mailto or tel.
    pub link: Option<String>,
    /// The address of a picture there.
    pub image: Option<String>,
    /// Text is selected.
    pub selected: bool,
    /// It takes text.
    pub editable: bool,
}

/// A line of the page's console.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleLine {
    /// Larger than that of any line before it.
    pub number: u64,
    /// The browser's word for it, such as log, warning or error.
    pub level: String,
    pub text: String,
    /// The address of the script or the file it is about, with the line and the column.
    pub place: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FromServer {
    FrameCapSupported,
    HostSetup {
        need: PreviewStreamHostSetupNeed,
        command: String,
    },
    Unavailable {
        message: String,
    },
    Viewport {
        width: u32,
        height: u32,
    },
    Control {
        can_operate: bool,
        controller: Controller,
        generation: u64,
        dialog: Option<Dialog>,
    },
    /// Whether the page takes text at a point.
    Probe {
        x: f64,
        y: f64,
        editable: bool,
    },
    /// What the viewer's copy key copied in the page.
    Clipboard {
        text: String,
    },
    Pointer(Pointer),
    Place(Place),
    FileChooser {
        id: String,
        multiple: bool,
        accept: String,
    },
    FileChooserClosed {
        id: String,
    },
    SelectMenu(SelectMenu),
    SelectMenuClosed {
        id: String,
    },
    /// The page opened another tab.
    Popup {
        tab_id: String,
    },
    Download {
        id: String,
        file_name: String,
        size_bytes: u64,
    },
    /// The viewer writes a note about the page, or no longer does when there is no tool.
    Note {
        tool: Option<NoteTool>,
        marks: NoteMarks,
    },
    /// The note the viewer finished.
    Noted(Box<Note>),
    Found(Found),
    /// The picture the viewer asked for: PNG, or JPEG when that is too large, in base64.
    Shot {
        picture: String,
    },
    /// Whether a viewer records the page. The video comes as a [`FromServer::Download`].
    Recording {
        on: bool,
    },
    /// Why the viewer does not get the picture or the video.
    Failed {
        message: String,
    },
    /// New lines of the console, the oldest first.
    Console {
        lines: Vec<ConsoleLine>,
    },
    /// Of a newer server.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseAction {
    Down,
    Up,
    Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseButton {
    #[default]
    None,
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyAction {
    Down,
    Up,
}

/// Positions are CSS pixels of the page; modifiers are 1 Alt, 2 Control, 4 Meta, 8 Shift.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FromViewer {
    /// The last picture was drawn.
    Ack,
    /// Nobody sees the pictures: the server stops drawing them.
    Pause,
    Resume,
    FrameCap {
        max_width: f64,
        max_height: f64,
    },
    TakeControl,
    ReleaseControl,
    #[serde(rename = "dialog")]
    AnswerDialog(DialogAnswer),
    Mouse {
        action: MouseAction,
        x: f64,
        y: f64,
        #[serde(default)]
        button: MouseButton,
        #[serde(default)]
        buttons: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        click_count: Option<u8>,
        #[serde(default)]
        modifiers: u8,
    },
    Wheel {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        #[serde(default)]
        modifiers: u8,
    },
    Key {
        action: KeyAction,
        key: String,
        #[serde(default)]
        code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default)]
        modifiers: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key_code: Option<u32>,
    },
    Text {
        text: String,
    },
    Resize {
        width: f64,
        height: f64,
    },
    Viewport {
        setting: PreviewViewportSetting,
    },
    Navigate {
        url: String,
    },
    History {
        delta: i32,
    },
    StopLoading,
    Reload {
        #[serde(default)]
        ignore_cache: bool,
    },
    #[serde(rename = "selectMenu")]
    ChooseOption {
        id: String,
        index: i64,
    },
    Probe {
        x: f64,
        y: f64,
    },
    /// Marks with this tool what a note is about; without one the note and its marks are gone.
    /// Until then the page gets no input but the wheel.
    Note {
        tool: Option<NoteTool>,
    },
    /// Tries a style on the marked elements.
    NoteStyle {
        property: String,
        value: String,
    },
    /// The note is written: `FromServer::Noted` answers, and the marks go.
    NoteDone,
    /// Marks a text wherever the page shows it and scrolls to the next place (1), the one before
    /// (-1), or the first one in sight while the text is still typed (0). An empty text ends it.
    Find {
        query: String,
        step: i32,
    },
    /// Asks for a picture of what the page shows.
    Shoot,
    /// Records the page, or ends that and asks for the video.
    Record {
        on: bool,
    },
    /// Asks for the console: what is still known of it after this line, and what comes. Without a
    /// line it ends.
    Console {
        after: Option<u64>,
    },
}

/// The user's answer to a [`Dialog`]. A name and a password go to the page's server only and are
/// kept nowhere.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogAnswer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialog_id: Option<String>,
    pub accept: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_challenge_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

impl std::fmt::Debug for DialogAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DialogAnswer")
            .field("dialog_id", &self.dialog_id)
            .field("accept", &self.accept)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_read_back() {
        let open = Open {
            thread_id: "a b&c".to_owned(),
            tab_id: "tab_1".to_owned(),
            max_width: 2560,
            max_height: 1600,
            quality: 70,
            interactive: true,
            paused: false,
        };
        let path = open.path();
        let query = path.split_once('?').unwrap().1;
        assert_eq!(Open::parse(query), Some(open));
        assert_eq!(Open::parse("threadId=a"), None);
        let odd = Open::parse("threadId=a&tabId=b&maxWidth=99999&maxHeight=-1&quality=nope");
        let odd = odd.unwrap();
        assert_eq!(
            (odd.max_width, odd.max_height, odd.quality),
            (MAX_FRAME_WIDTH, 800, 70)
        );
    }

    #[test]
    fn a_download_is_asked_for_by_its_three_names() {
        let path = download_path("a&b", "tab 1", "x/y");
        let query = path.strip_prefix("/api/preview-stream/download?").unwrap();
        assert_eq!(
            parse_query(query, "id"),
            Some(("a&b".to_owned(), "tab 1".to_owned(), "x/y".to_owned()))
        );
        assert_eq!(parse_query(query, "chooser"), None);
    }

    #[test]
    fn messages_keep_the_names_of_today() {
        let control = FromServer::Control {
            can_operate: true,
            controller: Controller::AnotherViewer,
            generation: 3,
            dialog: None,
        };
        assert_eq!(
            serde_json::to_value(control).unwrap(),
            serde_json::json!({
                "type": "control", "canOperate": true, "controller": "another-viewer",
                "generation": 3, "dialog": null
            })
        );
        let pointer = FromServer::Pointer(Pointer {
            phase: PointerPhase::Click,
            x: 1.5,
            y: 2.0,
            sequence: 7,
        });
        assert_eq!(
            serde_json::to_string(&pointer).unwrap(),
            r#"{"type":"pointer","phase":"click","x":1.5,"y":2.0,"sequence":7}"#
        );
        let noted = FromServer::Note {
            tool: Some(NoteTool::Select),
            marks: NoteMarks::default(),
        };
        let text = serde_json::to_string(&noted).unwrap();
        assert_eq!(serde_json::from_str::<FromServer>(&text).unwrap(), noted);
        let later: FromServer = serde_json::from_str(r#"{"type":"later","x":1}"#).unwrap();
        assert_eq!(later, FromServer::Unknown);
        for (text, message) in [
            (r#"{"type":"ack"}"#, FromViewer::Ack),
            (
                r#"{"type":"history","delta":-1}"#,
                FromViewer::History { delta: -1 },
            ),
            (
                r#"{"type":"find","query":"ab","step":1}"#,
                FromViewer::Find {
                    query: "ab".to_owned(),
                    step: 1,
                },
            ),
            (
                r#"{"type":"selectMenu","id":"a","index":2}"#,
                FromViewer::ChooseOption {
                    id: "a".to_owned(),
                    index: 2,
                },
            ),
        ] {
            assert_eq!(serde_json::from_str::<FromViewer>(text).unwrap(), message);
            assert_eq!(serde_json::to_string(&message).unwrap(), text);
        }
        let secret = FromViewer::AnswerDialog(DialogAnswer {
            accept: true,
            password: Some("hunter2".to_owned()),
            ..DialogAnswer::default()
        });
        assert!(!format!("{secret:?}").contains("hunter2"));
    }
}
