//! A browser that is not there, for the app with invented data. Every address shows the same
//! page; the path says what else happens, so that a test can see each of it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use vanish_client::contracts::{
    PreviewListResult, PreviewNavStatus, PreviewNavStatusIdle, PreviewNavStatusLoadFailed,
    PreviewNavStatusLoadFailedDownload, PreviewNavStatusLoading, PreviewNavStatusSuccess,
    PreviewOpenInput, PreviewRuntime, PreviewSessionSnapshot as Session, lit,
};
use vanish_client::preview::Picture;
use vanish_client::preview::wire::{ConsoleLine, FromViewer, MouseAction, Note, NoteTool, Place};

use super::commands::BrowserServer;
use super::view::{
    BrowserChooser, BrowserController, BrowserDialog, BrowserDialogKind, BrowserDownload,
    BrowserFound, BrowserLink, BrowserMenu, BrowserNeed, BrowserNoteMarks, BrowserNoteTool,
    BrowserOption, BrowserPageState, BrowserSetup, BrowserStyle,
};

pub const PAGE: &[u8] = include_bytes!("sample.jpeg");
const NOW: &str = "2026-12-23T20:00:00.000Z";

thread_local! {
    static PAGES: RefCell<HashMap<String, BrowserPageState>> = RefCell::new(HashMap::new());
    /// The tabs whose console was told.
    static TOLD: RefCell<HashSet<String>> = RefCell::default();
    static NEXT: Cell<u32> = const { Cell::new(1) };
    static PICTURE: RefCell<Option<Arc<Picture>>> = const { RefCell::new(None) };
}

/// No chat has a tab before one is opened.
pub fn tabs() -> PreviewListResult {
    PreviewListResult {
        sessions: Vec::new(),
        server_epoch: "sample".to_owned(),
        revision: 1,
    }
}

pub fn open(thread: &str, input: &PreviewOpenInput) -> Session {
    let number = NEXT.get();
    NEXT.set(number + 1);
    let mut session = Session {
        thread_id: thread.to_owned(),
        tab_id: format!("tab_{number}"),
        nav_status: PreviewNavStatus::Idle(PreviewNavStatusIdle { tag: lit::Idle }),
        can_go_back: false,
        can_go_forward: false,
        viewport: input.viewport.clone(),
        color_scheme: input.color_scheme,
        zoom_factor: input.zoom_factor,
        profile_id: input.profile_id.clone(),
        runtime: Some(PreviewRuntime::Server),
        headless: None,
        automation_owner: None,
        reveal: input.reveal,
        reveal_request: None,
        revealed: None,
        opener_tab_id: None,
        updated_at: NOW.to_owned(),
    };
    go(&mut session, input.url.as_deref());
    session
}

/// Shows an address in a tab.
pub fn go(session: &mut Session, url: Option<&str>) {
    let mut page = state(url.unwrap_or_default());
    let Some(url) = url.map(str::to_owned) else {
        page.drawn = false;
        PAGES.with_borrow_mut(|pages| pages.insert(session.tab_id.clone(), page));
        return;
    };
    let title = "Orders".to_owned();
    session.can_go_back = !matches!(session.nav_status, PreviewNavStatus::Idle(_));
    let failed = |code, description: &str, download| {
        PreviewNavStatus::LoadFailed(PreviewNavStatusLoadFailed {
            tag: lit::LoadFailed2,
            url: url.clone(),
            title: String::new(),
            code,
            description: description.to_owned(),
            download,
        })
    };
    session.nav_status = match path(&url) {
        "slow" => PreviewNavStatus::Loading(PreviewNavStatusLoading {
            tag: lit::Loading,
            url,
            title: String::new(),
        }),
        "down" => failed(-102, "ERR_CONNECTION_REFUSED", None),
        "file" => {
            let file = PreviewNavStatusLoadFailedDownload {
                id: "download_1".to_owned(),
                file_name: "orders.csv".to_owned(),
            };
            failed(-3, "ERR_ABORTED", Some(file))
        }
        _ => PreviewNavStatus::Success(PreviewNavStatusSuccess {
            tag: lit::Success,
            url,
            title,
        }),
    };
    PAGES.with_borrow_mut(|pages| pages.insert(session.tab_id.clone(), page));
}

fn path(url: &str) -> &str {
    let after = url.split_once("://").map_or(url, |(_, rest)| rest);
    after.split_once('/').map_or("", |(_, path)| path)
}

fn state(url: &str) -> BrowserPageState {
    let mut page = BrowserPageState {
        link: BrowserLink::Live,
        controller: Some(BrowserController::You),
        can_operate: true,
        drawn: true,
        ratio: Some(1000.0 / 640.0),
        ..BrowserPageState::default()
    };
    let asks = |kind, message: &str, text: &str| {
        Some(BrowserDialog {
            id: "1".to_owned(),
            kind,
            message: message.to_owned(),
            text: text.to_owned(),
        })
    };
    match path(url) {
        "alert" => page.dialog = asks(BrowserDialogKind::Alert, "The order was saved.", ""),
        "ask" => {
            page.dialog = asks(BrowserDialogKind::Prompt, "Name the new order", "H-2046");
        }
        "sign-in" => {
            let message = "http://localhost:5173 asks for a username and password.";
            page.dialog = asks(BrowserDialogKind::SignIn, message, "");
        }
        "files" => {
            page.chooser = Some(BrowserChooser {
                id: "1".to_owned(),
                multiple: true,
                endings: vec!["csv".to_owned()],
            });
        }
        "berths" => {
            let option = |label: &str, disabled| BrowserOption {
                label: label.to_owned(),
                disabled,
            };
            page.menu = Some(BrowserMenu {
                id: "1".to_owned(),
                options: vec![
                    option("All berths", false),
                    option("Berth 1", false),
                    option("Berth 2", true),
                ],
                selected: 0.0,
                x: 40.0,
                y: 60.0,
                width: 120.0,
                height: 24.0,
            });
        }
        "agent" => page.controller = Some(BrowserController::Agent),
        "other" => page.controller = Some(BrowserController::Other),
        "watch" => {
            page.controller = Some(BrowserController::Nobody);
            page.can_operate = false;
        }
        "still" => {
            page.stalled = true;
            page.drawn = false;
        }
        "broken" => {
            page = BrowserPageState {
                link: BrowserLink::Unavailable,
                message: Some("The browser is being installed.".to_owned()),
                ..BrowserPageState::default()
            };
        }
        "bare" => {
            page = BrowserPageState {
                link: BrowserLink::Setup,
                setup: Some(BrowserSetup {
                    need: BrowserNeed::Libraries,
                    command: "sudo apt-get install -y libnss3 libgbm1".to_owned(),
                }),
                ..BrowserPageState::default()
            };
        }
        _ => {}
    }
    page
}

/// A tab as its viewer has it.
pub fn page(tab: &str) -> BrowserPageState {
    PAGES
        .with_borrow(|pages| pages.get(tab).cloned())
        .unwrap_or_default()
}

pub fn picture() -> Option<Arc<Picture>> {
    PICTURE.with_borrow_mut(|held| {
        if held.is_none() {
            *held = Picture::read(PAGE).map(Arc::new);
        }
        held.clone()
    })
}

/// Does what the viewer of a tab asks. The address it goes to is told, for the list of tabs.
pub fn take(tab: &str, message: FromViewer) -> Option<String> {
    PAGES.with_borrow_mut(|pages| {
        let page = pages.get_mut(tab)?;
        match message {
            FromViewer::TakeControl => page.controller = Some(BrowserController::You),
            FromViewer::ReleaseControl => page.controller = Some(BrowserController::Nobody),
            FromViewer::AnswerDialog(_) => page.dialog = None,
            FromViewer::ChooseOption { .. } => page.menu = None,
            FromViewer::Navigate { url } => return Some(url),
            FromViewer::Note { tool } => {
                let marks = page.note.take();
                page.note = tool.map(|tool| BrowserNoteMarks {
                    tool: match tool {
                        NoteTool::Select => BrowserNoteTool::Select,
                        NoteTool::Region => BrowserNoteTool::Region,
                        NoteTool::Draw => BrowserNoteTool::Draw,
                        NoteTool::Erase => BrowserNoteTool::Erase,
                    },
                    ..marks.unwrap_or(NO_MARKS)
                });
            }
            FromViewer::Mouse {
                action: MouseAction::Down,
                ..
            } => {
                if let Some(marks) = &mut page.note {
                    mark(marks);
                }
            }
            FromViewer::NoteStyle { property, value } => {
                if let Some(style) = page.note.as_mut().and_then(|marks| {
                    let mut styles = marks.style.iter_mut();
                    styles.find(|style| style.property == property)
                }) {
                    style.value = value;
                }
            }
            FromViewer::NoteDone => page.note = None,
            FromViewer::Find { query, step } => page.found = find(page.found.as_ref(), query, step),
            FromViewer::Record { on } => page.recording = on,
            _ => {}
        }
        None
    })
}

const NO_MARKS: BrowserNoteMarks = BrowserNoteMarks {
    tool: BrowserNoteTool::Select,
    elements: 0,
    regions: 0,
    strokes: 0,
    first: None,
    style: Vec::new(),
};

/// A press with a tool, wherever it is.
fn mark(marks: &mut BrowserNoteMarks) {
    match marks.tool {
        BrowserNoteTool::Select => {
            marks.elements = 1;
            marks.first = Some("button.primary".to_owned());
            marks.style = [("color", "rgb(255, 255, 255)"), ("font-size", "14px")]
                .map(|(property, value)| BrowserStyle {
                    property: property.to_owned(),
                    value: value.to_owned(),
                })
                .into();
        }
        BrowserNoteTool::Region => marks.regions += 1,
        BrowserNoteTool::Draw => marks.strokes += 1,
        BrowserNoteTool::Erase => {
            let tool = marks.tool;
            *marks = BrowserNoteMarks { tool, ..NO_MARKS };
        }
    }
}

/// The note that is written about a tab's page, as if it were finished.
pub fn note(tab: &str) -> Option<Note> {
    let marks = page(tab).note?;
    Some(Note {
        page_url: "http://localhost:5173/".to_owned(),
        page_title: Some("Orders".to_owned()),
        elements: Vec::new(),
        element_ids: (0..marks.elements)
            .map(|at| format!("element_{at}"))
            .collect(),
        regions: marks.regions,
        strokes: marks.strokes,
        style_changes: Vec::new(),
        picture: None,
    })
}

/// The invented page has every text of up to eight letters three times.
fn find(before: Option<&BrowserFound>, query: String, step: i32) -> Option<BrowserFound> {
    if query.is_empty() {
        return None;
    }
    let count = if query.len() <= 8 { 3 } else { 0 };
    let now = before.map_or(0, |found| i64::from(found.at) - 1).max(0);
    let next = (now + i64::from(step)).checked_rem_euclid(i64::from(count));
    Some(BrowserFound {
        query,
        count,
        at: next.map_or(0, |next| u32::try_from(next + 1).unwrap_or_default()),
        more: false,
    })
}

/// The video of an invented page, which nobody can save.
pub fn recording() -> BrowserDownload {
    BrowserDownload {
        id: "recording_1".to_owned(),
        name: "recording.webm".to_owned(),
        bytes: 184_320.0,
    }
}

/// What the invented page logged, for whoever asks first.
pub fn console(tab: &str) -> Option<Vec<ConsoleLine>> {
    let line = |(number, level, text, place): (u64, &str, &str, Option<&str>)| ConsoleLine {
        number,
        level: level.to_owned(),
        text: text.to_owned(),
        place: place.map(|place| format!("http://localhost:5173/{place}")),
    };
    let lines = [
        (1, "log", "42 orders loaded", Some("src/orders.js:18:11")),
        (
            2,
            "debug",
            "{page: 1, size: 50}",
            Some("src/orders.js:19:11"),
        ),
        (
            3,
            "warning",
            "Berth 2 has no crane",
            Some("src/berths.js:7:13"),
        ),
        (
            4,
            "error",
            "Uncaught TypeError: Cannot read properties of undefined (reading 'crane')\n    at free (http://localhost:5173/src/berths.js:12:31)\n    at http://localhost:5173/src/orders.js:24:5",
            Some("src/berths.js:12:31"),
        ),
        (
            5,
            "error",
            "Failed to load resource: the server responded with a status of 404 (Not Found)",
            Some("api/tides:1"),
        ),
    ];
    let first = TOLD.with_borrow_mut(|told| told.insert(tab.to_owned()));
    first.then(|| lines.map(line).into())
}

/// A right click in the invented page finds a link everywhere.
pub fn place(x: f64, y: f64) -> Place {
    Place {
        x,
        y,
        link: Some("http://localhost:5173/berths".to_owned()),
        ..Place::default()
    }
}

/// The page got its files.
pub fn chosen(tab: &str) {
    PAGES.with_borrow_mut(|pages| {
        if let Some(page) = pages.get_mut(tab) {
            page.chooser = None;
        }
    });
}

pub fn servers() -> Vec<BrowserServer> {
    let server = |program: Option<&str>, port: u16| BrowserServer {
        program: program.map(str::to_owned),
        place: format!("localhost:{port}"),
        url: format!("http://localhost:{port}/"),
    };
    vec![server(Some("node"), 5173), server(None, 8080)]
}
