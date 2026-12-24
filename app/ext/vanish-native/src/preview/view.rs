//! The view of one page of the server's browser: it draws the pictures the server sends, and
//! sends what the mouse, a finger and the keyboard do.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use nsh_core::element::{Composition, ImageSrc, Lifecycle, clipboard_text, os, set_clipboard_text};
use nsh_core::keymap::{Keystroke, Modifiers as Held};
use nsh_core::prelude::*;
use nsh_core::{JsonValue, KeyCapture, KeyEvent, PointerType, TouchEvent, TouchPhase};
use tokio::sync::Notify;
use vanish_client::ServerKey;
use vanish_client::contracts::PreviewStreamHostSetupNeed;
use vanish_client::preview::wire::{
    ConsoleLine, Controller, Dialog, DialogAnswer, FromViewer, MouseAction, MouseButton, Note,
    NoteTool, PointerPhase, SelectMenu,
};
use vanish_client::preview::{
    BrowserTab, Button, Hand, KeyPress, Link, Modifiers, Picture, Point, Shown, TabEvent, TabState,
    note_details, note_summary,
};

use super::memory::FewPictures;
use super::{sample, tabs};
use crate::live;

/// Pixels a line of the wheel scrolls.
const LINE: f64 = 16.0;
/// A finger that moves less than this taps.
const TAP: f32 = 8.0;

/// How the page is reached.
#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum BrowserLink {
    #[default]
    Connecting,
    Live,
    /// The tab was closed.
    Gone,
    /// The server has no browser now.
    Unavailable,
    /// The server's computer lacks something the browser needs.
    Setup,
}

/// Who may use the page.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum BrowserController {
    /// This app.
    You,
    Agent,
    /// Another app that shows the page.
    Other,
    Nobody,
}

/// What a server's computer lacks.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum BrowserNeed {
    /// It forbids the sandbox pages are kept in.
    Sandbox,
    /// Libraries are missing.
    Libraries,
}

/// How the server's computer is made ready.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserSetup {
    pub need: BrowserNeed,
    /// To be run there, once.
    pub command: String,
}

/// The kind of a question.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum BrowserDialogKind {
    /// It only tells something.
    Alert,
    /// Yes or no.
    Confirm,
    /// It wants a text.
    Prompt,
    /// Whether to leave the page and lose what was typed.
    Leave,
    /// The page's server wants a name and a password.
    SignIn,
}

/// A question of the page that waits for its answer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserDialog {
    /// Tells one question from the next.
    pub id: String,
    pub kind: BrowserDialogKind,
    pub message: String,
    /// The text to start with.
    pub text: String,
}

/// The answer to a [`BrowserDialog`].
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserAnswer {
    pub accept: bool,
    /// For a question that wants a text.
    pub text: Option<String>,
    /// For the page's server, which alone gets them.
    pub name: Option<String>,
    pub password: Option<String>,
}

/// The page asks for files.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserChooser {
    pub id: String,
    pub multiple: bool,
    /// The endings it takes, without their dot; empty for all.
    pub endings: Vec<String>,
}

/// An option of a page's dropdown.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserOption {
    pub label: String,
    pub disabled: bool,
}

/// A dropdown of the page that is open, and where its box is in the view.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserMenu {
    pub id: String,
    pub options: Vec<BrowserOption>,
    /// -1 for none.
    pub selected: f64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What the mouse does on a page while the user writes a note about it.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum BrowserNoteTool {
    /// A click marks an element; Shift keeps the others.
    Select,
    /// A drag marks the elements in it, or an empty region.
    Region,
    Draw,
    /// A click takes a mark away.
    Erase,
}

/// One declaration of a style.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserStyle {
    pub property: String,
    pub value: String,
}

/// What the note that is being written marks.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserNoteMarks {
    pub tool: BrowserNoteTool,
    pub elements: u32,
    pub regions: u32,
    pub strokes: u32,
    /// The first marked element, as a style sheet would name it, and its style.
    pub first: Option<String>,
    pub style: Vec<BrowserStyle>,
}

/// A finished note, without the user's words.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserNote {
    pub page_url: String,
    pub page_title: Option<String>,
    /// "1 selected element, 2 marked regions".
    pub summary: String,
    /// For the message's record.
    pub details: JsonValue,
    /// The marks on the page, as PNG.
    pub picture: Option<Vec<u8>>,
}

/// What a search on the page found.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserFound {
    pub query: String,
    pub count: u32,
    /// Which of them is shown, from 1.
    pub at: u32,
    /// There are more than were counted.
    pub more: bool,
}

/// How much a line of a page's console matters.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum BrowserConsoleLevel {
    Error,
    Warning,
    Info,
    /// The page's own notes for its makers.
    Debug,
}

/// A line of a page's console.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserConsoleLine {
    /// Larger than that of any line before it.
    pub number: f64,
    pub level: BrowserConsoleLevel,
    pub text: SharedString,
    /// The address of the script or the file it is about, with the line and the column.
    pub place: Option<SharedString>,
}

/// A picture of the page.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserShot {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// What is at the place of a right click.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserPlace {
    /// In the view.
    pub x: f64,
    pub y: f64,
    /// Where a link there leads, which is the page's word.
    pub link: Option<String>,
    /// The address of a picture there.
    pub image: Option<String>,
    pub selected: bool,
    /// It takes text.
    pub editable: bool,
}

/// What the menu of a page does with its text.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum BrowserEdit {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// A page as its viewer has it, without its picture.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct BrowserPageState {
    pub link: BrowserLink,
    /// Why there is no browser.
    pub message: Option<String>,
    pub setup: Option<BrowserSetup>,
    /// Null until the server said it.
    pub controller: Option<BrowserController>,
    /// This app may take the page.
    pub can_operate: bool,
    pub dialog: Option<BrowserDialog>,
    pub chooser: Option<BrowserChooser>,
    pub menu: Option<BrowserMenu>,
    /// The user writes a note about the page, which gets no input meanwhile.
    pub note: Option<BrowserNoteMarks>,
    /// Null while nothing is searched for, or the page is another one.
    pub found: Option<BrowserFound>,
    /// The page is recorded for the user.
    pub recording: bool,
    /// There is a picture of the page.
    pub drawn: bool,
    /// The browser loaded the page and draws nothing.
    pub stalled: bool,
    /// The page's width by its height.
    pub ratio: Option<f64>,
}

/// Where an agent points, in the view.
#[derive(Debug, Clone, Copy, PartialEq, JsObject)]
pub struct BrowserPointer {
    pub x: f64,
    pub y: f64,
    /// It clicked there.
    pub click: bool,
}

/// A file the page downloaded.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserDownload {
    /// For `Browser.saveFile`.
    pub id: String,
    pub name: String,
    pub bytes: f64,
}

/// The props of [`BrowserPageView`].
#[derive(Clone, Copy, PartialEq, Props)]
pub struct BrowserPageViewProps {
    /// The server the chat is on.
    #[prop(default)]
    pub server: Prop<SharedString>,
    /// The chat.
    #[prop(default)]
    pub thread: Prop<SharedString>,
    /// Which of the chat's tabs.
    #[prop(default)]
    pub tab: Prop<SharedString>,
    /// The page takes the size of this view while this app has it.
    #[prop(default = true)]
    pub follow_size: Prop<bool>,
}

/// The events of [`BrowserPageView`].
#[derive(Debug, Clone, PartialEq, Event)]
#[expect(
    clippy::large_enum_variant,
    reason = "each one goes straight to the app"
)]
pub enum BrowserPageViewEvent {
    /// Something about the page is different.
    #[args(event)]
    State(BrowserPageState),
    /// An agent moved or clicked.
    #[args(event)]
    Pointer(BrowserPointer),
    /// The page opened this other tab.
    #[args(tab)]
    Popup(String),
    /// The page downloaded a file.
    #[args(event)]
    Download(BrowserDownload),
    /// The note is finished.
    #[args(event)]
    Note(BrowserNote),
    /// The picture that was asked for.
    #[args(event)]
    Shot(BrowserShot),
    /// Why there is no picture or no video.
    #[args(message)]
    Problem(String),
    /// New lines of the page's console, the oldest first.
    #[args(lines)]
    Console(Vec<BrowserConsoleLine>),
    /// A right click that the page did not keep for itself.
    #[args(event)]
    Place(BrowserPlace),
    /// The keys that leave the page were pressed.
    Leave,
}

/// A finger on the page.
#[derive(Clone, Copy)]
struct Finger {
    start: (f32, f32),
    last: (f32, f32),
    pans: bool,
}

/// The picture shown, and the one before it, which stays until this one is ready to be drawn.
#[derive(Clone, PartialEq)]
struct Pictures {
    now: ImageSrc,
    before: ImageSrc,
}

/// Lets the drawing hold a picture for as long as it needs it.
struct Pixels(Arc<Picture>);

impl AsRef<[u8]> for Pixels {
    fn as_ref(&self) -> &[u8] {
        (*self.0).as_ref()
    }
}

struct View {
    cx: Scope<BrowserPageViewEvent>,
    owner: Owner,
    /// Runs when the server sent something.
    woken: Arc<Notify>,
    tab: RefCell<Option<Rc<BrowserTab>>>,
    /// The tab of the invented browser.
    sample: RefCell<Option<String>>,
    /// The size of the view.
    space: Cell<(f64, f64)>,
    /// The size of the page.
    page: Cell<(f64, f64)>,
    /// The page is this app's.
    ours: Cell<bool>,
    pictures: Signal<Pictures>,
    /// Which picture is shown.
    number: Cell<Option<u64>>,
    /// What TSX heard last.
    told: RefCell<Option<BrowserPageState>>,
    keys: ElementRef,
    /// Where input methods show their window: the last click.
    caret: Signal<(f32, f32)>,
    hand: RefCell<Hand>,
    /// The press going on is a finger's.
    touch: Cell<bool>,
    finger: Cell<Option<Finger>>,
    /// The text that follows the key that was just sent with it.
    follows: RefCell<Option<String>>,
    _few: FewPictures,
}

fn held(modifiers: Held) -> Modifiers {
    Modifiers {
        alt: modifiers.alt,
        control: modifiers.ctrl,
        meta: modifiers.cmd,
        shift: modifiers.shift,
    }
}

fn point(x: Points, y: Points) -> Point {
    Point {
        x: f64::from(x.0),
        y: f64::from(y.0),
    }
}

/// Nothing to see.
fn blank() -> ImageSrc {
    ImageSrc::rgba(1, 1, [0; 4])
}

/// The keys that would do something in the app if the page did not take them. Those that type are
/// not among them: only a key that is not taken can start a character of an input method.
fn page_keys() -> KeyCapture {
    const KEYS: [&str; 14] = [
        "tab",
        "enter",
        "escape",
        "space",
        "backspace",
        "delete",
        "up",
        "down",
        "left",
        "right",
        "home",
        "end",
        "pageup",
        "pagedown",
    ];
    let with = ["", "shift+", "ctrl+", "ctrl+shift+", "alt+"];
    KeyCapture::keys(KEYS.into_iter().flat_map(|key| {
        with.into_iter()
            .filter_map(move |held| Keystroke::parse(&format!("{held}{key}"), os()).ok())
    }))
}

impl View {
    fn new(cx: Scope<BrowserPageViewEvent>) -> Self {
        Self {
            cx,
            owner: Owner::current(),
            woken: Arc::new(Notify::new()),
            tab: RefCell::default(),
            sample: RefCell::default(),
            space: Cell::default(),
            page: Cell::default(),
            ours: Cell::new(false),
            pictures: signal(Pictures {
                now: blank(),
                before: blank(),
            }),
            number: Cell::new(None),
            told: RefCell::default(),
            keys: element_ref(),
            caret: signal((0.0, 0.0)),
            hand: RefCell::default(),
            touch: Cell::new(false),
            finger: Cell::new(None),
            follows: RefCell::default(),
            _few: FewPictures::new(),
        }
    }

    fn tab(&self) -> Option<Rc<BrowserTab>> {
        self.tab.borrow().clone()
    }

    fn open(self: &Rc<Self>, server: &str, thread: &str, tab: &str, follow_size: bool) {
        let Some(client) = live::client() else {
            self.sample.replace(Some(tab.to_owned()));
            return self.read_sample();
        };
        let server = ServerKey::new(server);
        let tab = client.browser_tab(server, thread.into(), tab.to_owned());
        self.tab.replace(Some(Rc::new(tab)));
        self.start(follow_size);
    }

    fn start(&self, follow_size: bool) {
        let Some(tab) = self.tab() else {
            return;
        };
        let woken = self.woken.clone();
        tab.show(follow_size, move || woken.notify_one());
        self.measure();
        self.read();
    }

    fn close(&self) {
        self.release();
        if let Some(tab) = self.tab.take() {
            tab.hide();
        }
        self.sample.replace(None);
        self.ours.set(false);
        self.number.set(None);
        self.told.replace(None);
        self.pictures.set(Pictures {
            now: blank(),
            before: blank(),
        });
    }

    /// Reads the invented page.
    fn read_sample(&self) {
        let Some(state) = self.sample.borrow().as_deref().map(sample::page) else {
            return;
        };
        let picture = sample::picture().filter(|_| state.drawn && self.number.get().is_none());
        if let Some(picture) = picture {
            let (width, height) = (picture.width, picture.height);
            self.page.set((f64::from(width), f64::from(height)));
            self.number.set(Some(picture.number));
            self.pictures.set(Pictures {
                now: ImageSrc::rgba(width, height, Pixels(picture)),
                before: blank(),
            });
        }
        self.ours
            .set(state.controller == Some(BrowserController::You));
        self.tell(state);
    }

    fn shown(&self) -> Shown {
        Shown {
            view: self.space.get(),
            page: self.page.get(),
        }
    }

    /// Reads what the server sent, and tells TSX what is different.
    fn read(&self) {
        let Some(tab) = self.tab() else {
            return self.read_sample();
        };
        let events = tab.take();
        let state = tab.state();
        if let Some((width, height)) = state.page {
            self.page.set((f64::from(width), f64::from(height)));
        }
        let picture = tab.picture();
        if let Some(picture) = picture
            && self.number.get() != Some(picture.number)
        {
            self.number.set(Some(picture.number));
            let (width, height) = (picture.width, picture.height);
            let now = ImageSrc::rgba(width, height, Pixels(picture));
            self.pictures.update(|pictures| {
                pictures.before = std::mem::replace(&mut pictures.now, now);
            });
        }
        let ours = state.is_ours();
        if self.ours.replace(ours) && !ours {
            // What was down there is somebody else's now.
            self.hand.borrow_mut().forget();
            self.finger.set(None);
        }
        self.tell(self.describe(&state));
        for event in events {
            self.happened(event);
        }
    }

    fn describe(&self, state: &TabState) -> BrowserPageState {
        let (link, message, setup) = match &state.link {
            Link::Connecting => (BrowserLink::Connecting, None, None),
            Link::Live => (BrowserLink::Live, None, None),
            Link::Gone => (BrowserLink::Gone, None, None),
            Link::Unavailable(why) => (BrowserLink::Unavailable, Some(why.clone()), None),
            Link::HostSetup(setup) => {
                let need = match setup.need {
                    PreviewStreamHostSetupNeed::Sandbox => BrowserNeed::Sandbox,
                    PreviewStreamHostSetupNeed::Libraries => BrowserNeed::Libraries,
                };
                let command = setup.command.clone();
                (
                    BrowserLink::Setup,
                    None,
                    Some(BrowserSetup { need, command }),
                )
            }
        };
        BrowserPageState {
            link,
            message,
            setup,
            controller: state.controller.map(|controller| match controller {
                Controller::You => BrowserController::You,
                Controller::Agent => BrowserController::Agent,
                Controller::AnotherViewer => BrowserController::Other,
                Controller::Unclaimed => BrowserController::Nobody,
            }),
            can_operate: state.can_operate,
            dialog: state.dialog.as_ref().map(dialog),
            chooser: state.chooser.as_ref().map(|chooser| BrowserChooser {
                id: chooser.id.clone(),
                multiple: chooser.multiple,
                endings: endings(&chooser.accept),
            }),
            menu: state.menu.as_ref().and_then(|menu| self.menu(menu)),
            note: state.note.as_ref().map(|(tool, marks)| BrowserNoteMarks {
                tool: match tool {
                    NoteTool::Select => BrowserNoteTool::Select,
                    NoteTool::Region => BrowserNoteTool::Region,
                    NoteTool::Draw => BrowserNoteTool::Draw,
                    NoteTool::Erase => BrowserNoteTool::Erase,
                },
                elements: marks.elements,
                regions: marks.regions,
                strokes: marks.strokes,
                first: marks.first.clone(),
                style: styles(&marks.style),
            }),
            found: state.found.as_ref().map(|found| BrowserFound {
                query: found.query.clone(),
                count: found.count,
                at: found.at,
                more: found.more,
            }),
            recording: state.recording,
            drawn: self.number.get().is_some(),
            stalled: state.stalled,
            ratio: state
                .page
                .filter(|page| page.1 > 0)
                .map(|(width, height)| f64::from(width) / f64::from(height)),
        }
    }

    fn menu(&self, menu: &SelectMenu) -> Option<BrowserMenu> {
        let shown = self.shown();
        let corner = |x, y| shown.in_view(Point { x, y });
        let (top, bottom) = (
            corner(menu.x, menu.y)?,
            corner(menu.x + menu.width, menu.y + menu.height)?,
        );
        let options = menu.options.iter().map(|option| BrowserOption {
            label: option.label.clone(),
            disabled: option.disabled,
        });
        Some(BrowserMenu {
            id: menu.id.clone(),
            options: options.collect(),
            #[expect(clippy::cast_precision_loss, reason = "a dropdown has few options")]
            selected: menu.selected_index as f64,
            x: top.x,
            y: top.y,
            width: bottom.x - top.x,
            height: bottom.y - top.y,
        })
    }

    fn tell(&self, state: BrowserPageState) {
        if self.told.borrow().as_ref() == Some(&state) {
            return;
        }
        self.told.replace(Some(state.clone()));
        self.cx.emit(BrowserPageViewEvent::State(state));
    }

    fn happened(&self, event: TabEvent) {
        let event = match event {
            TabEvent::Pointed(pointer) => {
                let place = Point {
                    x: pointer.x,
                    y: pointer.y,
                };
                let Some(place) = self.shown().in_view(place).filter(|_| !self.ours.get()) else {
                    return;
                };
                BrowserPageViewEvent::Pointer(BrowserPointer {
                    x: place.x,
                    y: place.y,
                    click: pointer.phase == PointerPhase::Click,
                })
            }
            TabEvent::Popup(tab) => BrowserPageViewEvent::Popup(tab),
            #[expect(clippy::cast_precision_loss, reason = "exact up to 9 petabytes")]
            TabEvent::Downloaded { id, name, bytes } => {
                BrowserPageViewEvent::Download(BrowserDownload {
                    id,
                    name,
                    bytes: bytes as f64,
                })
            }
            TabEvent::Noted(note) => BrowserPageViewEvent::Note(finished(&note)),
            TabEvent::Shot(picture) => match STANDARD.decode(picture) {
                Ok(bytes) => BrowserPageViewEvent::Shot(shot(bytes)),
                Err(error) => {
                    let message = format!("The picture of the page cannot be read: {error}");
                    BrowserPageViewEvent::Problem(message)
                }
            },
            TabEvent::Failed(message) => BrowserPageViewEvent::Problem(message),
            TabEvent::Logged(lines) => {
                BrowserPageViewEvent::Console(lines.into_iter().map(logged).collect())
            }
            TabEvent::Place(place) => {
                let (x, y) = (place.x, place.y);
                let Some(at) = self.shown().in_view(Point { x, y }) else {
                    return;
                };
                BrowserPageViewEvent::Place(BrowserPlace {
                    x: at.x,
                    y: at.y,
                    link: place.link,
                    image: place.image,
                    selected: place.selected,
                    editable: place.editable,
                })
            }
            TabEvent::Copied(text) => {
                // The write happens whether or not somebody waits for it.
                self.owner.run(|| drop(set_clipboard_text(text)));
                return;
            }
            TabEvent::TakesText { editable, .. } => {
                if editable {
                    self.keys.focus();
                } else {
                    self.keys.blur();
                }
                return;
            }
        };
        self.cx.emit(event);
    }

    // The size.

    fn laid_out(&self, width: f32, height: f32) {
        self.space.set((f64::from(width), f64::from(height)));
        self.measure();
        // A dropdown moves with the page.
        self.read();
    }

    fn measure(&self) {
        if let Some(tab) = self.tab() {
            let scale = untracked(pixel_ratio);
            tab.resize(self.space.get(), f64::from(scale));
        }
    }

    // The mouse.

    fn send(&self, message: FromViewer) -> bool {
        if let Some(tab) = self.tab() {
            return tab.send(message);
        }
        let Some(tab) = self.sample.borrow().clone() else {
            return false;
        };
        match message {
            FromViewer::NoteDone => {
                if let Some(note) = sample::note(&tab) {
                    self.cx.emit(BrowserPageViewEvent::Note(finished(&note)));
                }
            }
            FromViewer::Shoot => {
                let picture = shot(sample::PAGE.to_vec());
                self.cx.emit(BrowserPageViewEvent::Shot(picture));
            }
            FromViewer::Mouse {
                action: MouseAction::Up,
                button: MouseButton::Right,
                x,
                y,
                ..
            } => self.happened(TabEvent::Place(sample::place(x, y))),
            FromViewer::Record { on: false } => {
                self.cx
                    .emit(BrowserPageViewEvent::Download(sample::recording()));
            }
            _ => {}
        }
        if let Some(url) = sample::take(&tab, message) {
            tabs::go_sample(&tab, &url);
        }
        self.read_sample();
        true
    }

    fn on_page(&self, at: Point, clamp: bool) -> Option<Point> {
        let drawn = self.ours.get() && self.number.get().is_some();
        self.shown().on_page(at, clamp).filter(|_| drawn)
    }

    fn take_keyboard(&self, at: Point) {
        #[expect(clippy::cast_possible_truncation, reason = "a place in the view")]
        self.caret.set((at.x as f32, at.y as f32));
        self.keys.focus();
    }

    fn press(&self, event: &ResponderEvent) {
        let at = point(event.location.x, event.location.y);
        if self.touch.get() {
            let start = (event.location.x.0, event.location.y.0);
            self.finger.set(Some(Finger {
                start,
                last: start,
                pans: false,
            }));
            return;
        }
        let Some(page) = self.on_page(at, false) else {
            return;
        };
        self.take_keyboard(at);
        let down = self.hand.borrow_mut().down(
            Button::Left,
            at,
            page,
            held(event.modifiers),
            Instant::now(),
        );
        self.send(down);
    }

    fn drag(&self, event: &ResponderEvent) {
        let at = point(event.location.x, event.location.y);
        if let Some(finger) = self.finger.get() {
            return self.pan(finger, at, (event.location.x.0, event.location.y.0));
        }
        if !self.hand.borrow().presses() {
            return;
        }
        if let Some(page) = self.on_page(at, true) {
            let moved = self.hand.borrow_mut().moved(page, held(event.modifiers));
            self.send(moved);
        }
    }

    /// The finger drags the page, as the wheel turns it.
    fn pan(&self, mut finger: Finger, at: Point, now: (f32, f32)) {
        let moved = (now.0 - finger.start.0).hypot(now.1 - finger.start.1);
        if !finger.pans && moved < TAP {
            return;
        }
        finger.pans = true;
        let by = (finger.last.0 - now.0, finger.last.1 - now.1);
        finger.last = now;
        self.finger.set(Some(finger));
        let Some((_, _, width, _)) = self.shown().frame() else {
            return;
        };
        let scale = self.page.get().0 / width;
        if let Some(page) = self.on_page(at, true) {
            let delta = Point {
                x: f64::from(by.0) * scale,
                y: f64::from(by.1) * scale,
            };
            self.send(Hand::wheel(page, delta, Modifiers::default()));
        }
    }

    fn lift(&self, event: &ResponderEvent) {
        let at = point(event.location.x, event.location.y);
        if let Some(finger) = self.finger.take() {
            if !finger.pans {
                self.tap(at);
            }
            return;
        }
        let page = self.on_page(at, true).unwrap_or_default();
        let up = self
            .hand
            .borrow_mut()
            .up(Button::Left, page, held(event.modifiers));
        if let Some(up) = up {
            self.send(up);
        }
    }

    /// A finger tapped. The keyboard comes only where the page takes text, which it is asked.
    fn tap(&self, at: Point) {
        let Some(page) = self.on_page(at, false) else {
            return;
        };
        #[expect(clippy::cast_possible_truncation, reason = "a place in the view")]
        self.caret.set((at.x as f32, at.y as f32));
        self.send(FromViewer::Probe {
            x: page.x,
            y: page.y,
        });
        self.click(Button::Left, at, page, Modifiers::default());
    }

    fn click(&self, button: Button, at: Point, page: Point, modifiers: Modifiers) {
        let messages = {
            let mut hand = self.hand.borrow_mut();
            let moved = hand.moved(page, modifiers);
            let down = hand.down(button, at, page, modifiers, Instant::now());
            [Some(moved), Some(down), hand.up(button, page, modifiers)]
        };
        for message in messages.into_iter().flatten() {
            self.send(message);
        }
    }

    fn hover(&self, event: &MouseEvent) {
        // While a button is down the drag hears the moves.
        if event.pressed_button.is_some() || self.hand.borrow().presses() {
            return;
        }
        if let Some(page) = self.on_page(point(event.position.x, event.position.y), false) {
            let moved = self.hand.borrow_mut().moved(page, held(event.modifiers));
            self.send(moved);
        }
    }

    fn aux_click(&self, event: &AuxClickEvent) {
        let button = match event.button {
            AuxClickButton::Right => Button::Right,
            AuxClickButton::Middle => Button::Middle,
            AuxClickButton::Back => return self.go(-1),
            AuxClickButton::Forward => return self.go(1),
            _ => return,
        };
        let at = point(event.position.x, event.position.y);
        if let Some(page) = self.on_page(at, false) {
            self.take_keyboard(at);
            self.click(button, at, page, held(event.modifiers));
        }
    }

    fn wheel(&self, event: &WheelEvent) {
        let delta = match event.delta {
            WheelDelta::Lines(lines) => Point {
                x: f64::from(lines.x) * LINE,
                y: f64::from(lines.y) * LINE,
            },
            WheelDelta::Points(points) => point(points.x, points.y),
        };
        if let Some(page) = self.on_page(point(event.position.x, event.position.y), false) {
            self.send(Hand::wheel(page, delta, held(event.modifiers)));
        }
    }

    /// Lets go of every button and key.
    fn release(&self) {
        self.finger.set(None);
        let messages = self.hand.borrow_mut().release();
        for message in messages {
            self.send(message);
        }
    }

    fn go(&self, delta: i32) {
        self.send(FromViewer::History { delta });
    }

    // The keyboard.

    fn key(self: &Rc<Self>, event: &KeyEvent, down: bool) {
        self.follows.replace(None);
        if event.is_composing || event.key.as_str() == "Unidentified" {
            return;
        }
        let modifiers = held(event.modifiers);
        let shift = modifiers.shift;
        // A character of a third level is text: Control and Alt are held to type it.
        let shortcut = (modifiers.control || modifiers.meta) && !event.modifiers.alt_graph;
        let key = event.key.as_str();
        if key == "Escape" && shift {
            if down {
                self.keys.blur();
                self.cx.emit(BrowserPageViewEvent::Leave);
            }
            return;
        }
        if (shortcut && key.eq_ignore_ascii_case("v")) || (shift && key == "Insert") {
            if down {
                self.paste();
            }
            return;
        }
        let typed = key.chars().count() == 1;
        if event.modifiers.alt_graph && typed {
            // The text event brings it.
            return;
        }
        let press = KeyPress {
            key: key.to_owned(),
            code: event.code.as_str().to_owned(),
            modifiers,
        };
        if !down {
            let up = self.hand.borrow_mut().key_up(press);
            self.send(up);
            return;
        }
        if typed && !shortcut && !event.default_prevented {
            self.follows.replace(Some(key.to_owned()));
        }
        let message = self.hand.borrow_mut().key_down(press);
        self.send(message);
    }

    /// Text that no key was sent for: of an input method, a character of several keys, or on
    /// Windows any character.
    fn typed(&self, text: &str) {
        if self.follows.take().as_deref() == Some(text) || text.is_empty() {
            return;
        }
        let text = text.to_owned();
        if cfg!(windows) {
            let message = self.hand.borrow_mut().typed(text);
            self.send(message);
        } else {
            self.write(text);
        }
    }

    fn write(&self, text: String) {
        if !text.is_empty() {
            self.send(FromViewer::Text { text });
        }
    }

    fn paste(self: &Rc<Self>) {
        let view = self.clone();
        self.owner.run(|| {
            let text = clipboard_text();
            drop(live::keep_running(async move { view.write(text.await) }));
        });
    }

    fn lost_keyboard(&self) {
        let messages = self.hand.borrow_mut().release_keys();
        for message in messages {
            self.send(message);
        }
    }
}

fn styles(style: &BTreeMap<String, String>) -> Vec<BrowserStyle> {
    let declaration = |(property, value): (&String, &String)| BrowserStyle {
        property: property.clone(),
        value: value.clone(),
    };
    style.iter().map(declaration).collect()
}

fn shot(bytes: Vec<u8>) -> BrowserShot {
    let extension = if bytes.starts_with(b"\x89PNG") {
        "png"
    } else {
        "jpg"
    };
    BrowserShot {
        name: format!("browser-page.{extension}"),
        bytes,
    }
}

fn logged(line: ConsoleLine) -> BrowserConsoleLine {
    BrowserConsoleLine {
        #[expect(clippy::cast_precision_loss, reason = "nobody logs so many lines")]
        number: line.number as f64,
        level: match line.level.as_str() {
            "error" | "assert" => BrowserConsoleLevel::Error,
            "warning" => BrowserConsoleLevel::Warning,
            "debug" | "verbose" => BrowserConsoleLevel::Debug,
            _ => BrowserConsoleLevel::Info,
        },
        text: line.text.into(),
        place: line.place.map(Into::into),
    }
}

fn finished(note: &Note) -> BrowserNote {
    let picture = note.picture.as_deref().and_then(|picture| {
        let picture = STANDARD.decode(picture);
        picture
            .inspect_err(|error| eprintln!("vanish: the picture of a note cannot be read: {error}"))
            .ok()
    });
    BrowserNote {
        page_url: note.page_url.clone(),
        page_title: note.page_title.clone(),
        summary: note_summary(note),
        details: note_details(note),
        picture,
    }
}

fn dialog(dialog: &Dialog) -> BrowserDialog {
    BrowserDialog {
        id: dialog.dialog_id.clone(),
        kind: match dialog.r#type.as_str() {
            "confirm" => BrowserDialogKind::Confirm,
            "prompt" => BrowserDialogKind::Prompt,
            "beforeunload" => BrowserDialogKind::Leave,
            "auth" => BrowserDialogKind::SignIn,
            _ => BrowserDialogKind::Alert,
        },
        message: dialog.message.clone(),
        text: dialog.default_value.clone(),
    }
}

/// The endings in an `accept` attribute. Kinds such as `image/*` name no ending: then every file
/// can be chosen, and the page decides.
fn endings(accept: &str) -> Vec<String> {
    let parts = accept
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty());
    let endings: Option<Vec<String>> = parts
        .map(|part| part.strip_prefix('.').map(str::to_lowercase))
        .collect();
    endings.unwrap_or_default()
}

/// The methods of a [`BrowserPageView`]'s ref. What needs the page to be this app's answers
/// whether it was.
pub struct BrowserPageViewApi {
    view: Rc<View>,
    props: BrowserPageViewProps,
}

#[methods]
impl BrowserPageViewApi {
    /// Gives the page the keyboard.
    pub fn focus(&self) {
        self.view.keys.focus();
    }

    /// Goes to an address.
    pub fn navigate(&self, url: String) -> bool {
        self.view.send(FromViewer::Navigate { url })
    }

    /// Goes back (-1) or forward (1).
    pub fn go(&self, delta: i32) {
        self.view.go(delta);
    }

    /// Loads the page again.
    pub fn reload(&self) {
        self.view.send(FromViewer::Reload {
            ignore_cache: false,
        });
    }

    /// Stops loading.
    pub fn stop(&self) {
        self.view.send(FromViewer::StopLoading);
    }

    /// Takes the page, also from an agent.
    pub fn take_control(&self) {
        self.view.send(FromViewer::TakeControl);
    }

    /// Gives the page back.
    pub fn release_control(&self) {
        self.view.release();
        self.view.send(FromViewer::ReleaseControl);
    }

    /// Answers the page's question.
    pub fn answer(&self, answer: BrowserAnswer) {
        let asked = self.view.tab().and_then(|tab| tab.state().dialog);
        self.view.send(FromViewer::AnswerDialog(DialogAnswer {
            dialog_id: asked.as_ref().map(|dialog| dialog.dialog_id.clone()),
            accept: answer.accept,
            prompt_text: answer.text,
            auth_challenge_id: asked.and_then(|dialog| dialog.auth_challenge_id),
            username: answer.name,
            password: answer.password,
        }));
    }

    /// Chooses an option of the page's dropdown, or closes it with -1.
    pub fn choose(&self, menu: String, option: f64) {
        #[expect(clippy::cast_possible_truncation, reason = "the place of an option")]
        let index = option as i64;
        if index >= 0 {
            self.view.send(FromViewer::ChooseOption { id: menu, index });
        }
        if let Some(tab) = self.view.tab() {
            tab.close_menu();
        }
        self.view.read();
        if self.view.ours.get() {
            self.view.keys.focus();
        }
    }

    /// Marks with this tool what a note is about. Without one the note is given up.
    pub fn note(&self, tool: Option<BrowserNoteTool>) {
        let tool = tool.map(|tool| match tool {
            BrowserNoteTool::Select => NoteTool::Select,
            BrowserNoteTool::Region => NoteTool::Region,
            BrowserNoteTool::Draw => NoteTool::Draw,
            BrowserNoteTool::Erase => NoteTool::Erase,
        });
        self.view.send(FromViewer::Note { tool });
    }

    /// Tries a style on the marked elements.
    pub fn note_style(&self, property: String, value: String) {
        self.view.send(FromViewer::NoteStyle { property, value });
    }

    /// Finishes the note: the event `note` brings it, and the marks go.
    pub fn note_done(&self) {
        self.view.send(FromViewer::NoteDone);
    }

    /// What an entry of the page's menu says, as its keys do.
    pub fn edit(&self, edit: BrowserEdit) {
        self.view.keys.focus();
        let key = match edit {
            BrowserEdit::Cut => 'X',
            BrowserEdit::Copy => 'C',
            BrowserEdit::SelectAll => 'A',
            BrowserEdit::Paste => return self.view.paste(),
        };
        let press = KeyPress {
            key: key.to_ascii_lowercase().to_string(),
            code: format!("Key{key}"),
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
        };
        let messages = {
            let mut hand = self.view.hand.borrow_mut();
            [hand.key_down(press.clone()), hand.key_up(press)]
        };
        for message in messages {
            self.view.send(message);
        }
    }

    /// Marks a text wherever the page shows it, and goes to the next place (1), the one before (-1)
    /// or, while it is typed, the first one in sight (0). An empty text ends the search.
    pub fn find(&self, query: String, step: i32) -> bool {
        self.view.send(FromViewer::Find { query, step })
    }

    /// Asks for a picture of what the page shows: the event `shot` brings it.
    pub fn shoot(&self) -> bool {
        self.view.send(FromViewer::Shoot)
    }

    /// Follows the page's console, or no longer: the event `console` brings its lines. Whoever
    /// follows it again gets what came meanwhile.
    pub fn console(&self, on: bool) {
        if let Some(tab) = self.view.tab() {
            return tab.follow_console(on);
        }
        let tab = self.view.sample.borrow().clone();
        if let Some(lines) = tab.filter(|_| on).and_then(|tab| sample::console(&tab)) {
            self.view.happened(TabEvent::Logged(lines));
        }
    }

    /// Records the page, or ends that: the event `download` offers the video.
    pub fn record(&self, on: bool) -> bool {
        self.view.send(FromViewer::Record { on })
    }

    /// Connects again after the server had no browser.
    pub fn retry(&self) {
        if let Some(tab) = self.view.tab() {
            tab.hide();
            self.view.start(self.props.follow_size.get_untracked());
        }
    }
}

/// A page of the server's browser. It draws the page as the server's browser sends it, and while
/// the page is this app's, the mouse and the keyboard go to it.
#[component(methods = BrowserPageViewApi)]
pub fn BrowserPageView(
    props: BrowserPageViewProps,
    cx: Scope<BrowserPageViewEvent>,
) -> impl IntoElement {
    let view = Rc::new(View::new(cx));
    cx.methods(BrowserPageViewApi {
        view: view.clone(),
        props,
    });

    // Which page: another tab under the same view is another one.
    {
        let view = view.clone();
        effect(move || {
            let (server, thread, tab) = (props.server.get(), props.thread.get(), props.tab.get());
            let follow_size = props.follow_size.get();
            untracked(|| view.open(&server, &thread, &tab, follow_size));
            let view = view.clone();
            cleanup(move || view.close());
        });
    }
    // The page, as it comes.
    {
        let view = view.clone();
        spawn(async move {
            loop {
                view.woken.notified().await;
                view.read();
            }
        });
    }
    // Another screen has other pixels.
    {
        let view = view.clone();
        effect(move || {
            pixel_ratio();
            untracked(|| view.measure());
        });
    }
    // A key that goes up in another window is never heard of.
    {
        let view = view.clone();
        effect(move || {
            if lifecycle() != Lifecycle::Active {
                untracked(|| view.release());
            }
        });
    }

    let on = || view.clone();
    let (layout, press, drag, lift, stop) = (on(), on(), on(), on(), on());
    let (touch, hover, aux, wheel) = (on(), on(), on(), on());
    let pictures = view.pictures;
    let screen = nsh_core::prelude::view()
        .absolute()
        .inset_0()
        .role(AccessibilityRole::Image)
        .label("Picture of the page")
        .child(
            image(move || pictures.with(|pictures| pictures.now.clone()))
                .placeholder(move || pictures.with(|pictures| pictures.before.clone()))
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ResizeMode::Contain),
        )
        .on_layout(move |frame: &Bounds<Points>| {
            layout.laid_out(frame.size.width.0, frame.size.height.0);
        })
        .on_touch(move |event: &TouchEvent| {
            if event.phase == TouchPhase::Start {
                let finger = |kind| kind == PointerType::Touch;
                let touches = event.points.iter().any(|point| finger(point.pointer_type));
                touch.touch.set(touches);
            }
        })
        .claim_touches(TouchClaim::on_start())
        .on_responder_grant(move |event: &ResponderEvent| press.press(event))
        .on_responder_move(move |event: &ResponderEvent| drag.drag(event))
        .on_responder_release(move |event: &ResponderEvent| lift.lift(event))
        .on_responder_terminate(move |_: &ResponderEvent| stop.release())
        .on_mouse_move(move |event: &MouseEvent| hover.hover(event))
        .on_aux_click(move |event: &AuxClickEvent| aux.aux_click(event))
        .on_wheel(move |event: &WheelEvent| wheel.wheel(event));

    // The keyboard goes to a small view at the last click, where input methods show their window.
    // It lies under the page: to one the pointer can never reach, Windows gives no keyboard.
    let (down, up, typed, blur) = (on(), on(), on(), on());
    let caret = view.caret;
    let keys = nsh_core::prelude::view()
        .element_ref(&view.keys)
        .absolute()
        .left(move || Length::from(Points(caret.get().0)))
        .top(move || Length::from(Points(caret.get().1)))
        .w(Points(1.0))
        .h(Points(16.0))
        .focusable(true)
        .capture_keys(page_keys())
        .label("Browser page")
        .accessibility_description("Press Shift+Escape to leave the browser page.")
        .on_key_down(move |event: &KeyEvent| down.key(event, true))
        .on_key_up(move |event: &KeyEvent| up.key(event, false))
        .on_text_input(move |text: &str| typed.typed(text))
        .on_composition_change(|_: &Composition| {})
        .on_blur(move || blur.lost_keyboard());

    nsh_core::prelude::view()
        .overflow_hidden()
        .child(keys)
        .child(screen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_endings_narrow_the_files_to_choose_from() {
        assert_eq!(endings(" .PNG, .jpg "), ["png", "jpg"]);
        assert!(endings("image/*,.png").is_empty());
        assert!(endings("").is_empty());
    }
}
