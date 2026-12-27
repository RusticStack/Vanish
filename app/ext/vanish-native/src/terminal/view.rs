//! The view of one terminal: it draws the screen, and sends what the keyboard and the mouse do.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use nsh_core::element::{
    Composition, Os, Spawned, clipboard_text, dismiss_keyboard, keyboard_height, os,
    set_clipboard_text, timer,
};
use nsh_core::keymap::{Keystroke, Modifiers, When};
use nsh_core::prelude::*;
use tokio::sync::Notify;
use vanish_client::terminal::{
    FindState, Frame, Grain, KeyBytes, LinkHit, Modes, MouseAction, MouseButton as Button,
    MouseEvent as Report, MouseReports, Screen, Size, TerminalState as State, TerminalStatus,
    bindings, mouse, paste, wheel_arrows,
};

use super::number;
use super::paint::{Colors, Metrics, Place, Scene, Widths, above_at, over_bar, paint, thumb};
use super::shell::{self, Key, Shell};
use super::touch::{TerminalHeld, Word};
use crate::live;

/// Presses this close in time and place count as one double or triple click.
const CLICK_TIME: f64 = 500.0;
const CLICK_SPACE: f32 = 4.0;
/// How often a drag beyond the edge scrolls.
const DRAG_SCROLL: Duration = Duration::from_millis(50);
/// Rows of one notch of the wheel.
const NOTCH: f32 = 3.0;

/// How long a finger rests before it selects.
const LONG_PRESS: Duration = Duration::from_millis(400);
/// How far a finger may slip and still be a tap.
const SLIP: f32 = 8.0;
/// One step of the way the screen goes on after a swipe, what it keeps of its speed at each, and
/// the speed in points a millisecond below which it stands.
const GLIDE: Duration = Duration::from_millis(16);
const GLIDE_KEEPS: f32 = 0.95;
const GLIDE_ENDS: f32 = 0.05;

/// What a terminal's shell does.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum TerminalPhase {
    Connecting,
    Starting,
    Running,
    Exited,
    Closed,
    Failed,
}

/// The state of a terminal's shell.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TerminalState {
    /// What it does.
    pub status: TerminalPhase,
    /// How it ended.
    pub exit_code: Option<f64>,
    /// The signal that ended it, not on Windows.
    pub signal: Option<f64>,
    /// What went wrong, for the user.
    pub message: Option<String>,
}

impl From<&State> for TerminalState {
    fn from(state: &State) -> Self {
        Self {
            status: match state.status {
                TerminalStatus::Connecting => TerminalPhase::Connecting,
                TerminalStatus::Starting => TerminalPhase::Starting,
                TerminalStatus::Running => TerminalPhase::Running,
                TerminalStatus::Exited => TerminalPhase::Exited,
                TerminalStatus::Closed => TerminalPhase::Closed,
                TerminalStatus::Failed => TerminalPhase::Failed,
            },
            exit_code: number(state.exit_code),
            signal: number(state.exit_signal),
            message: state.error.clone(),
        }
    }
}

/// Where a search stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, JsObject)]
pub struct TerminalFind {
    /// From 1, the newest; 0 without matches.
    pub current: u32,
    /// How many matches there are.
    pub count: u32,
}

impl From<FindState> for TerminalFind {
    fn from(state: FindState) -> Self {
        let number = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
        Self {
            current: number(state.current),
            count: number(state.count),
        }
    }
}

/// What a link in the output leads to.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum TerminalLinkKind {
    Web,
    File,
}

/// A link that was opened.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TerminalLink {
    /// What it leads to.
    pub kind: TerminalLinkKind,
    /// The address, or the path without its line.
    pub target: String,
    /// The line of a file, from 1.
    pub line: Option<u32>,
    /// The column of a file, from 1.
    pub column: Option<u32>,
}

impl From<&LinkHit> for TerminalLink {
    fn from(link: &LinkHit) -> Self {
        if link.url {
            return Self {
                kind: TerminalLinkKind::Web,
                target: link.target.clone(),
                line: None,
                column: None,
            };
        }
        let mut target = link.target.as_str();
        let mut numbers = Vec::new();
        while numbers.len() < 2
            && let Some((path, number)) = target.rsplit_once(':')
            && let Ok(number) = number.parse::<u32>()
            && !path.is_empty()
        {
            target = path;
            numbers.insert(0, number);
        }
        Self {
            kind: TerminalLinkKind::File,
            target: target.to_owned(),
            line: numbers.first().copied(),
            column: numbers.get(1).copied(),
        }
    }
}

/// Selected text and where it stood.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TerminalExcerpt {
    /// The text.
    pub text: String,
    /// Its first row, from 1 for the oldest one held.
    pub first_line: u32,
    /// Its last row.
    pub last_line: u32,
}

/// The props of [`TerminalView`].
#[derive(Clone, Copy, PartialEq, Props)]
pub struct TerminalViewProps {
    /// The server the chat is on.
    #[prop(default)]
    pub server: Prop<SharedString>,
    /// The chat.
    #[prop(default)]
    pub thread: Prop<SharedString>,
    /// The project a new chat will be in; a chat that exists knows its own.
    pub project: Prop<Option<SharedString>>,
    /// Which of the chat's terminals.
    #[prop(default)]
    pub terminal: Prop<SharedString>,
    /// The font; the theme's when null.
    pub font_family: Prop<Option<SharedString>>,
    /// The size of the text in points.
    #[prop(default = Points(12.0))]
    pub font_size: Prop<Points>,
    /// What screen readers call it.
    pub accessibility_label: Prop<Option<SharedString>>,
}

/// The events of [`TerminalView`].
#[derive(Debug, Clone, PartialEq, Event)]
pub enum TerminalViewEvent {
    /// The shell started, ended or failed.
    #[args(event)]
    State(TerminalState),
    /// A link was opened with Control and a click.
    #[args(event)]
    Link(TerminalLink),
    /// Something is selected now, or nothing any more.
    #[args(selected)]
    Selection(bool),
    /// The search stands elsewhere: a new query, a step, new output.
    #[args(event)]
    Find(TerminalFind),
    /// The keys of the search were pressed.
    FindRequest,
    /// What is held for the next key: it was used up.
    #[args(event)]
    Held(TerminalHeld),
    /// A command did not reach the shell: what failed, and why.
    #[args(title, message)]
    Failure(SharedString, String),
}

/// What a press started.
#[derive(Clone)]
enum Drag {
    Select,
    /// The program hears of the mouse.
    Report,
    /// The scroll bar, held this far below the thumb's top.
    Bar(f32),
    /// A link, opened unless the pointer leaves it.
    Link(LinkHit),
    /// A finger that may still tap, swipe or rest.
    Finger {
        x: f32,
        y: f32,
    },
    /// A finger that scrolls: where and when it was last, and its speed in points a millisecond.
    Swipe {
        y: f32,
        time: f64,
        speed: f32,
    },
}

#[derive(Clone, Copy, Default)]
struct Clicks {
    count: u32,
    time: f64,
    x: f32,
    y: f32,
}

struct Shown {
    key: Key,
    shell: Rc<Shell>,
}

struct View {
    cx: Scope<TerminalViewEvent>,
    owner: Owner,
    /// Runs when the shell printed something.
    woken: Arc<Notify>,
    shown: RefCell<Option<Shown>>,
    metrics: Memo<Metrics>,
    /// The size of the view.
    space: Cell<(f32, f32)>,
    /// The size in cells, known once the view is laid out.
    size: Signal<Option<Size>>,
    /// Counts what makes the screen different.
    changes: Signal<u64>,
    /// Counts frames read.
    frames: Signal<u64>,
    frame: RefCell<Frame>,
    widths: RefCell<Widths>,
    focused: Signal<bool>,
    composing: Signal<Option<String>>,
    link: Signal<Option<LinkHit>>,
    scrolling: Signal<bool>,
    /// Where the cursor is on the view: input methods show their window there.
    caret: Signal<(f32, f32)>,
    keys: ElementRef,
    drag: RefCell<Option<Drag>>,
    clicks: Cell<Clicks>,
    /// Scrolls while a drag is held beyond the edge or after a swipe, or waits for a long press.
    edge: RefCell<Option<Spawned<()>>>,
    /// What a phone's keyboard is putting together.
    word: RefCell<Word>,
    held: Cell<TerminalHeld>,
    pointer: Cell<(f32, f32)>,
    /// Parts of a row that the wheel turned.
    turned: Cell<f32>,
    /// The cell of the last report of the mouse.
    reported: Cell<Option<(usize, usize)>>,
    // What TSX heard last.
    state: RefCell<Option<State>>,
    selected: Cell<bool>,
    found: Cell<FindState>,
}

/// Fingers and a keyboard on the screen, not a mouse and keys.
fn touch() -> bool {
    os() == Os::Android
}

fn control(modifiers: Modifiers) -> bool {
    modifiers.ctrl || modifiers.cmd
}

/// Not those the platform keeps for itself, such as Ctrl+Q: binding one is a panic.
fn bindable(keys: &str, os: Os) -> bool {
    Keystroke::parse(keys, os).is_ok_and(|keystroke| keystroke.reserved(os).is_none())
}

/// What a key does to the terminal it is typed into.
type KeyAction = Box<dyn Fn(&Rc<View>)>;

impl View {
    fn new(props: TerminalViewProps, cx: Scope<TerminalViewEvent>) -> Self {
        Self {
            cx,
            owner: Owner::current(),
            woken: Arc::new(Notify::new()),
            shown: RefCell::new(None),
            metrics: computed(move || {
                let family = props.font_family.get();
                Metrics::read(family.as_deref(), props.font_size.get().0)
            }),
            space: Cell::new((0.0, 0.0)),
            size: signal(None),
            changes: signal(0),
            frames: signal(0),
            frame: RefCell::default(),
            widths: RefCell::default(),
            focused: signal(false),
            composing: signal(None),
            link: signal(None),
            scrolling: signal(false),
            caret: signal((0.0, 0.0)),
            keys: element_ref(),
            drag: RefCell::new(None),
            clicks: Cell::default(),
            edge: RefCell::new(None),
            word: RefCell::default(),
            held: Cell::default(),
            pointer: Cell::default(),
            turned: Cell::new(0.0),
            reported: Cell::new(None),
            state: RefCell::new(None),
            selected: Cell::new(false),
            found: Cell::default(),
        }
    }

    fn shell(&self) -> Option<Rc<Shell>> {
        Some(self.shown.borrow().as_ref()?.shell.clone())
    }

    /// Changes the screen, and draws it when that is due.
    fn change<R>(&self, change: impl FnOnce(&mut Screen) -> R) -> Option<R> {
        let result = self.shell()?.read(change);
        self.changed();
        Some(result)
    }

    fn changed(&self) {
        self.changes.update(|count| *count += 1);
    }

    fn modes(&self) -> Modes {
        self.shell()
            .map(|shell| shell.read(|screen| screen.modes()))
            .unwrap_or_default()
    }

    /// Follows the shell of `key` until the view closes or shows another one.
    fn open(self: &Rc<Self>, key: Key, project: Option<&str>, size: Size) {
        let shell = shell::take(&key, project);
        *self.shown.borrow_mut() = Some(Shown {
            key,
            shell: shell.clone(),
        });
        self.follow(&shell, size);
    }

    fn follow(&self, shell: &Shell, size: Size) {
        let pixels = self.metrics.with_untracked(Metrics::pixels);
        shell.show(size, pixels, Colors::read().theme, self.woken.clone());
        self.changed();
    }

    fn close(&self) {
        self.stop_drag();
        if self.link.with_untracked(Option::is_some) {
            self.link.set(None);
        }
        self.state.replace(None);
        if let Some(Shown { key, shell }) = self.shown.borrow_mut().take() {
            shell.read(Screen::stop_find);
            shell::put(key, shell);
        }
    }

    /// Reads what the screen shows and tells TSX what is different.
    fn read(&self, colors: &Colors) {
        let Some(shell) = self.shell() else {
            return;
        };
        let (selected, found) = shell.read(|screen| {
            screen.frame(&colors.theme, &mut self.frame.borrow_mut());
            (screen.has_selection(), screen.find_state())
        });
        let place = self.frame.borrow().cursor.map(|cursor| {
            self.metrics.with(|metrics| {
                let top = metrics.top(usize::from(cursor.row));
                (metrics.left(cursor.column), top)
            })
        });
        if let Some(place) = place
            && self.caret.get_untracked() != place
        {
            self.caret.set(place);
        }
        self.frames.update(|count| *count += 1);
        if self.selected.replace(selected) != selected {
            self.cx.emit(TerminalViewEvent::Selection(selected));
        }
        if self.found.replace(found) != found {
            self.cx.emit(TerminalViewEvent::Find(found.into()));
        }
        let state = shell.state();
        if self.state.borrow().as_ref() != Some(&state) {
            self.cx.emit(TerminalViewEvent::State((&state).into()));
            self.state.replace(Some(state));
        }
    }

    fn laid_out(&self, width: f32, height: f32) {
        self.space.set((width, height));
        self.fit();
        self.changed();
    }

    /// Gives the shell the size that fits, if there is room for one.
    fn fit(&self) {
        let (width, height) = self.space.get();
        let fits = self
            .metrics
            .with_untracked(|metrics| metrics.fits(width, height));
        let Some(size) = fits.filter(|size| self.size.get_untracked() != Some(*size)) else {
            return;
        };
        self.size.set(Some(size));
        if let Some(shell) = self.shell() {
            shell.resize(size);
        }
    }

    // The keyboard.

    /// Sends what was typed. The newest output shows again, and the selection goes.
    fn send(&self, text: String) {
        let Some(shell) = self.shell().filter(|_| !text.is_empty()) else {
            return;
        };
        let moved = shell.read(|screen| {
            let moved = !screen.is_following() || screen.has_selection();
            screen.clear_selection();
            screen.scroll_to_end();
            moved
        });
        shell.write(text);
        if let Some(client) = live::client() {
            client.note_use();
        }
        if moved {
            self.changed();
        }
    }

    /// Typed text, with the keys held for it.
    fn type_text(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        let held = self.let_go();
        self.send(held.text(text));
    }

    /// A key by its name, with the keys held for it.
    fn type_key(&self, key: &str) {
        let held = self.let_go();
        let find = |name: &str| {
            let (_, bytes) = bindings().into_iter().find(|(keys, _)| keys == name)?;
            Some(bytes.encode(self.modes()))
        };
        if let Some(bytes) = find(&held.name(key)).or_else(|| find(key)) {
            self.send(bytes);
        }
    }

    fn let_go(&self) -> TerminalHeld {
        let held = self.held.take();
        if held.any() {
            self.cx
                .emit(TerminalViewEvent::Held(TerminalHeld::default()));
        }
        held
    }

    /// The word a phone's keyboard puts together reads `text` now.
    fn compose(&self, text: &str) {
        let (gone, new) = self.word.borrow_mut().change(text);
        if gone > 0 {
            self.send("\x7f".repeat(gone));
        }
        self.type_text(&new);
    }

    fn typed(&self, text: &str) {
        if !touch() {
            return self.send(text.to_owned());
        }
        self.compose(text);
        self.word.borrow_mut().end();
    }

    fn composing(self: &Rc<Self>, now: &Composition) {
        if !touch() {
            self.composing.set(now.composing.then(|| now.text.clone()));
        } else if now.composing {
            self.compose(&now.text);
        } else if !self.word.borrow().is_empty() {
            // Erased, or let go because the keyboard went: then the word stays as it is.
            let view = self.clone();
            self.owner.run(|| {
                spawn(async move {
                    timer(GLIDE).await;
                    if view.focused.get_untracked() {
                        view.compose("");
                    }
                    view.word.borrow_mut().end();
                })
            });
        }
    }

    fn copy(&self) -> bool {
        let Some(text) = self.change(|screen| {
            let text = screen.selected_text();
            screen.clear_selection();
            text
        }) else {
            return false;
        };
        let Some(text) = text else { return false };
        // The write happens whether or not somebody waits for it.
        drop(set_clipboard_text(text));
        true
    }

    fn paste(self: &Rc<Self>) {
        let view = self.clone();
        self.owner.run(|| {
            let text = clipboard_text();
            spawn(async move {
                let text = text.await;
                view.send(paste(&text, view.modes()));
            });
        });
    }

    /// Scrolls by whole screens unless a program has the screen to itself.
    fn page(&self, older: bool, bytes: &KeyBytes) {
        let modes = self.modes();
        if modes.alternate_screen {
            return self.send(bytes.encode(modes));
        }
        let rows = self
            .size
            .get_untracked()
            .map_or(1, |size| i64::from(size.rows));
        let rows = (rows - 1).max(1);
        self.change(|screen| screen.scroll_by(if older { -rows } else { rows }));
    }

    /// Goes to the oldest or the newest output unless a program has the screen to itself.
    fn reach(&self, oldest: bool, bytes: &KeyBytes) {
        let modes = self.modes();
        if modes.alternate_screen {
            return self.send(bytes.encode(modes));
        }
        self.change(|screen| {
            if oldest {
                screen.scroll_to(0);
            } else {
                screen.scroll_to_end();
            }
        });
    }

    fn bind_keys(self: &Rc<Self>) {
        let bind = |keys: &str, run: KeyAction| {
            let view = self.clone();
            let options = KeyOptions {
                when: When::Always,
                repeat: true,
                for_focus: true,
                ..KeyOptions::default()
            };
            on_key_with(keys, options, move |_| run(&view));
        };
        for (keys, bytes) in bindings() {
            if !bindable(&keys, os()) {
                continue;
            }
            match keys.as_str() {
                // Copies a selection; the next one interrupts.
                "ctrl+c" => bind(
                    &keys,
                    Box::new(|view| {
                        if !view.copy() {
                            view.send("\x03".to_owned());
                        }
                    }),
                ),
                // On Linux it belongs to the program.
                "ctrl+v" if os() == Os::Windows => bind(&keys, Box::new(Self::paste)),
                "shift+pageup" => bind(&keys, Box::new(move |view| view.page(true, &bytes))),
                "shift+pagedown" => bind(&keys, Box::new(move |view| view.page(false, &bytes))),
                "ctrl+shift+home" => bind(&keys, Box::new(move |view| view.reach(true, &bytes))),
                "ctrl+shift+end" => bind(&keys, Box::new(move |view| view.reach(false, &bytes))),
                _ => bind(
                    &keys,
                    Box::new(move |view| view.send(bytes.encode(view.modes()))),
                ),
            }
        }
        for keys in ["ctrl+shift+c", "ctrl+insert"] {
            bind(
                keys,
                Box::new(|view| {
                    view.copy();
                }),
            );
        }
        for keys in ["ctrl+shift+v", "shift+insert"] {
            bind(keys, Box::new(Self::paste));
        }
        bind(
            "ctrl+shift+a",
            Box::new(|view| {
                view.change(Screen::select_all);
            }),
        );
        bind(
            "ctrl+shift+f",
            Box::new(|view| view.cx.emit(TerminalViewEvent::FindRequest)),
        );
    }

    /// The keyboard came or went; some programs ask to hear of it.
    fn focus(&self, focused: bool) {
        self.focused.set(focused);
        if !focused {
            self.composing.set(None);
        }
        if self.modes().focus_reports
            && let Some(shell) = self.shell()
        {
            shell.write(if focused { "\x1b[I" } else { "\x1b[O" }.to_owned());
        }
    }

    // The mouse.

    fn place(&self, x: f32, y: f32) -> Option<Place> {
        let size = self.shell()?.read(|screen| screen.size());
        Some(
            self.metrics
                .with_untracked(|metrics| metrics.place(x, y, size)),
        )
    }

    fn report(
        &self,
        action: MouseAction,
        button: Option<Button>,
        place: Place,
        modifiers: Modifiers,
    ) -> bool {
        let modes = self.modes();
        let cell = |cell: usize| u16::try_from(cell).unwrap_or(u16::MAX);
        let event = Report {
            action,
            button,
            column: cell(place.cell),
            row: cell(place.row),
            shift: modifiers.shift,
            alt: modifiers.alt,
            ctrl: modifiers.ctrl,
        };
        self.reported.set(Some((place.row, place.cell)));
        match (mouse(event, modes), self.shell()) {
            (Some(report), Some(shell)) => {
                shell.report(report, !modes.sgr_mouse);
                true
            }
            _ => false,
        }
    }

    /// Whether the program takes the mouse. Shift and Control keep it from it.
    fn reports(&self, modifiers: Modifiers) -> bool {
        !modifiers.shift && !control(modifiers) && self.modes().mouse != MouseReports::None
    }

    fn press(&self, x: f32, y: f32, time: f64, modifiers: Modifiers) {
        self.keys.focus();
        self.pointer.set((x, y));
        let Some(place) = self.place(x, y) else {
            return;
        };
        let (width, height) = self.space.get();
        let (above, rows, total) = {
            let frame = self.frame.borrow();
            (frame.above, frame.rows.len(), frame.total)
        };
        if over_bar(x, width)
            && let Some((top, long)) = thumb(above, rows, total, height)
        {
            // Beside the thumb: it comes to the pointer.
            let held = if (top..top + long).contains(&y) {
                y - top
            } else {
                long / 2.0
            };
            self.scrolling.set(true);
            *self.drag.borrow_mut() = Some(Drag::Bar(held));
            self.scroll_bar(y - held);
            return;
        }
        if control(modifiers)
            && let Some(link) = self.link_at(place)
        {
            *self.drag.borrow_mut() = Some(Drag::Link(link));
            return;
        }
        if self.reports(modifiers) {
            self.report(MouseAction::Press, Some(Button::Left), place, modifiers);
            *self.drag.borrow_mut() = Some(Drag::Report);
            return;
        }
        let last = self.clicks.get();
        let again = time - last.time < CLICK_TIME
            && (x - last.x).abs() <= CLICK_SPACE
            && (y - last.y).abs() <= CLICK_SPACE;
        let count = if again { last.count % 3 + 1 } else { 1 };
        self.clicks.set(Clicks { count, time, x, y });
        let grain = match count {
            1 => Grain::Character,
            2 => Grain::Word,
            _ => Grain::Line,
        };
        self.change(|screen| {
            if modifiers.shift && screen.has_selection() {
                screen.select_to(place.row, place.cell, place.boundary);
            } else {
                screen.select(place.row, place.cell, place.boundary, grain);
            }
        });
        *self.drag.borrow_mut() = Some(Drag::Select);
    }

    fn drag(self: &Rc<Self>, x: f32, y: f32, modifiers: Modifiers) {
        self.pointer.set((x, y));
        let Some(place) = self.place(x, y) else {
            return;
        };
        let drag = self.drag.borrow().clone();
        match drag {
            Some(Drag::Select) => {
                self.change(|screen| screen.select_to(place.row, place.cell, place.boundary));
                self.scroll_at_edge();
            }
            Some(Drag::Report) if self.reported.get() != Some((place.row, place.cell)) => {
                self.report(MouseAction::Move, Some(Button::Left), place, modifiers);
            }
            Some(Drag::Bar(held)) => self.scroll_bar(y - held),
            _ => {}
        }
    }

    fn release(&self, x: f32, y: f32, modifiers: Modifiers) {
        let drag = self.drag.borrow().clone();
        self.stop_drag();
        let Some(place) = self.place(x, y) else {
            return;
        };
        match drag {
            Some(Drag::Report) => {
                self.report(MouseAction::Release, Some(Button::Left), place, modifiers);
            }
            Some(Drag::Link(link)) if self.link_at(place).as_ref() == Some(&link) => {
                self.cx.emit(TerminalViewEvent::Link((&link).into()));
            }
            _ => {}
        }
    }

    // A finger.

    fn touched(self: &Rc<Self>, x: f32, y: f32, time: f64) {
        self.pointer.set((x, y));
        // One that stops a swipe's way does nothing else.
        if self
            .edge
            .borrow_mut()
            .take()
            .map(|glide| glide.cancel())
            .is_some()
        {
            *self.drag.borrow_mut() = Some(Drag::Swipe {
                y,
                time,
                speed: 0.0,
            });
            return;
        }
        *self.drag.borrow_mut() = Some(Drag::Finger { x, y });
        let view = self.clone();
        let rest = self
            .owner
            .run(|| set_timeout(LONG_PRESS, move || view.rested()));
        *self.edge.borrow_mut() = Some(rest);
    }

    /// The finger stayed where it was: it selects the word under it, and more as it moves on.
    fn rested(&self) {
        let (x, y) = self.pointer.get();
        if !matches!(*self.drag.borrow(), Some(Drag::Finger { .. })) {
            return;
        }
        if let Some(place) = self.place(x, y) {
            self.edge.borrow_mut().take();
            *self.drag.borrow_mut() = Some(Drag::Select);
            self.change(|screen| {
                screen.select(place.row, place.cell, place.boundary, Grain::Word);
            });
        }
    }

    fn swiped(&self, x: f32, y: f32, time: f64) {
        let drag = self.drag.borrow().clone();
        let next = match drag {
            Some(Drag::Finger {
                x: from_x,
                y: from_y,
            }) => {
                if (x - from_x).hypot(y - from_y) <= SLIP {
                    return;
                }
                if let Some(rest) = self.edge.borrow_mut().take() {
                    rest.cancel();
                }
                self.turned.set(0.0);
                Drag::Swipe {
                    y,
                    time,
                    speed: 0.0,
                }
            }
            Some(Drag::Swipe {
                y: last,
                time: before,
                speed,
            }) => {
                #[allow(clippy::cast_possible_truncation)]
                let passed = (time - before).max(1.0) as f32;
                self.turn((last - y) / self.line(), x, y, Modifiers::default());
                let speed = speed * 0.3 + (last - y) / passed * 0.7;
                Drag::Swipe { y, time, speed }
            }
            _ => return,
        };
        self.pointer.set((x, y));
        *self.drag.borrow_mut() = Some(next);
    }

    fn lifted(self: &Rc<Self>, x: f32, y: f32) {
        let drag = self.drag.borrow().clone();
        self.stop_drag();
        match drag {
            Some(Drag::Finger { .. }) => self.tapped(x, y),
            Some(Drag::Swipe { speed, .. }) if speed.abs() > GLIDE_ENDS => self.glide(speed),
            _ => {}
        }
    }

    fn tapped(&self, x: f32, y: f32) {
        let Some(place) = self.place(x, y) else {
            return;
        };
        if self
            .shell()
            .is_some_and(|shell| shell.read(|screen| screen.has_selection()))
        {
            self.change(Screen::clear_selection);
            return;
        }
        if let Some(link) = self.link_at(place).filter(|link| link.url) {
            self.cx.emit(TerminalViewEvent::Link((&link).into()));
            return;
        }
        if self.reports(Modifiers::default()) {
            for action in [MouseAction::Press, MouseAction::Release] {
                self.report(action, Some(Button::Left), place, Modifiers::default());
            }
        }
        self.ask_keyboard();
    }

    /// Takes the keyboard; one that was put away while the view had the focus comes again.
    fn ask_keyboard(&self) {
        if touch() && self.focused.get_untracked() && untracked(keyboard_height).0 <= 0.0 {
            dismiss_keyboard();
        }
        self.keys.focus();
    }

    fn glide(self: &Rc<Self>, mut speed: f32) {
        let view = self.clone();
        let glide = self.owner.run(|| {
            spawn(async move {
                #[allow(clippy::cast_precision_loss)]
                let step = GLIDE.as_millis() as f32;
                while speed.abs() > GLIDE_ENDS {
                    timer(GLIDE).await;
                    let (x, y) = view.pointer.get();
                    view.turn(speed * step / view.line(), x, y, Modifiers::default());
                    speed *= GLIDE_KEEPS;
                }
                view.edge.borrow_mut().take();
            })
        });
        *self.edge.borrow_mut() = Some(glide);
    }

    fn line(&self) -> f32 {
        self.metrics.with_untracked(|metrics| metrics.line)
    }

    fn stop_drag(&self) {
        *self.drag.borrow_mut() = None;
        if let Some(edge) = self.edge.borrow_mut().take() {
            edge.cancel();
        }
        if self.scrolling.get_untracked() {
            self.scrolling.set(false);
        }
    }

    fn beyond(&self) -> i64 {
        let height = self.space.get().1;
        self.metrics
            .with_untracked(|metrics| metrics.beyond(self.pointer.get().1, height))
    }

    /// Scrolls for as long as a selection is dragged past the first or the last row.
    fn scroll_at_edge(self: &Rc<Self>) {
        if self.beyond() == 0 || self.edge.borrow().is_some() {
            return;
        }
        let view = self.clone();
        let edge = self.owner.run(|| {
            set_interval(DRAG_SCROLL, move || {
                let (x, y) = view.pointer.get();
                let rows = view.beyond();
                let Some(place) = view.place(x, y).filter(|_| rows != 0) else {
                    return;
                };
                view.change(|screen| {
                    screen.scroll_by(rows);
                    screen.select_to(place.row, place.cell, place.boundary);
                });
            })
        });
        *self.edge.borrow_mut() = Some(edge);
    }

    fn scroll_bar(&self, top: f32) {
        let height = self.space.get().1;
        let above = {
            let frame = self.frame.borrow();
            above_at(top, frame.rows.len(), frame.total, height)
        };
        self.change(|screen| screen.scroll_to(above));
    }

    fn link_at(&self, place: Place) -> Option<LinkHit> {
        self.shell()?
            .read(|screen| screen.links_at(place.row, place.cell))
            .into_iter()
            .next()
    }

    fn hover(&self, x: f32, y: f32, modifiers: Modifiers) {
        // While a button is down the drag hears the moves.
        if self.drag.borrow().is_some() {
            return;
        }
        let Some(place) = self.place(x, y) else {
            return;
        };
        let moved = self.reported.get() != Some((place.row, place.cell));
        if moved && self.reports(modifiers) {
            self.report(MouseAction::Move, None, place, modifiers);
        }
        self.reported.set(Some((place.row, place.cell)));
        let link = (!over_bar(x, self.space.get().0))
            .then(|| self.link_at(place))
            .flatten();
        if self.link.with_untracked(|held| *held != link) {
            self.link.set(link);
        }
    }

    fn middle(self: &Rc<Self>, x: f32, y: f32, modifiers: Modifiers) {
        if self.reports(modifiers)
            && let Some(place) = self.place(x, y)
        {
            self.report(MouseAction::Press, Some(Button::Middle), place, modifiers);
            self.report(MouseAction::Release, Some(Button::Middle), place, modifiers);
        } else if os() == Os::Linux {
            self.paste();
        }
    }

    fn wheel(&self, event: &WheelEvent) {
        let rows = match event.delta {
            WheelDelta::Lines(lines) => lines.y * NOTCH,
            WheelDelta::Points(points) => points.y.0 / self.line(),
        };
        self.turn(
            rows,
            event.position.x.0,
            event.position.y.0,
            event.modifiers,
        );
    }

    /// Scrolls, or tells the program that has the screen to itself.
    fn turn(&self, rows: f32, x: f32, y: f32, modifiers: Modifiers) {
        let turned = self.turned.get();
        // Another direction starts anew.
        let turned = if turned * rows < 0.0 {
            rows
        } else {
            turned + rows
        };
        #[allow(clippy::cast_possible_truncation)]
        let whole = turned.trunc() as i32;
        #[allow(clippy::cast_precision_loss)]
        self.turned.set(turned - whole as f32);
        if whole == 0 {
            return;
        }
        if self.reports(modifiers) {
            if let Some(place) = self.place(x, y) {
                let button = if whole < 0 {
                    Button::WheelUp
                } else {
                    Button::WheelDown
                };
                // Programs count notches, not rows.
                for _ in 0..(whole.unsigned_abs().div_ceil(3)).min(20) {
                    self.report(MouseAction::Press, Some(button), place, modifiers);
                }
            }
        } else if let Some(arrows) = wheel_arrows(whole, self.modes()) {
            if let Some(shell) = self.shell() {
                shell.write(arrows);
            }
        } else {
            self.change(|screen| screen.scroll_by(i64::from(whole)));
            self.hover(x, y, modifiers);
        }
    }

    // Commands.

    /// Runs something that waits for the server, as long as the view is there.
    fn later<F: Future<Output = Result<(), String>> + 'static>(
        self: &Rc<Self>,
        failure: &'static str,
        run: impl FnOnce(Rc<Self>, Key, Rc<Shell>) -> F,
    ) {
        let Some((key, shell)) = self
            .shown
            .borrow()
            .as_ref()
            .map(|shown| (shown.key.clone(), shown.shell.clone()))
        else {
            return;
        };
        let view = self.clone();
        let done = run(self.clone(), key, shell);
        self.owner.run(|| {
            spawn(async move {
                if let Err(message) = done.await {
                    view.cx
                        .emit(TerminalViewEvent::Failure(failure.into(), message));
                }
            });
        });
    }

    fn clear(self: &Rc<Self>) {
        self.later("Could not clear the terminal", |_, key, shell| async move {
            shell.clear(&key).await
        });
    }

    fn restart(self: &Rc<Self>) {
        self.later(
            "Could not restart the shell",
            |view, key, shell| async move {
                shell.end(&key).await?;
                let same = view.shell().is_some_and(|now| Rc::ptr_eq(&now, &shell));
                if let Some(size) = view.size.get_untracked().filter(|_| same) {
                    view.follow(&shell, size);
                }
                Ok(())
            },
        );
    }
}

/// The methods of a [`TerminalView`]'s ref.
pub struct TerminalViewApi {
    view: Rc<View>,
}

#[methods]
impl TerminalViewApi {
    /// Takes the keyboard.
    pub fn focus(&self) {
        self.view.ask_keyboard();
    }

    /// Types text as if it came from the keyboard.
    pub fn type_text(&self, text: String) {
        self.view.type_text(&text);
    }

    /// Presses a key by its name: `up`, `escape`, `tab`.
    pub fn press_key(&self, key: String) {
        self.view.type_key(&key);
    }

    /// Holds Control and Alt for the next key; `onHeld` says when it used them.
    pub fn hold(&self, ctrl: bool, alt: bool) {
        self.view.held.set(TerminalHeld { ctrl, alt });
    }

    /// Copies what is selected and lets go of it.
    pub fn copy(&self) {
        self.view.copy();
    }

    /// Sends the text of the clipboard to the program.
    pub fn paste(&self) {
        self.view.paste();
    }

    /// Selects everything, the history too.
    pub fn select_all(&self) {
        self.view.change(Screen::select_all);
    }

    /// Lets go of what is selected.
    pub fn deselect(&self) {
        self.view.change(Screen::clear_selection);
    }

    /// What is selected, or null.
    pub fn selection(&self) -> Option<TerminalExcerpt> {
        let number = |row: usize| u32::try_from(row).unwrap_or(u32::MAX);
        self.view.shell()?.read(|screen| {
            let (first, last) = screen.selected_rows()?;
            Some(TerminalExcerpt {
                text: screen.selected_text()?,
                first_line: number(first),
                last_line: number(last),
            })
        })
    }

    /// Empties the screen and the history.
    pub fn clear(&self) {
        self.view.clear();
    }

    /// Ends the shell, if it runs, and starts another.
    pub fn restart(&self) {
        self.view.restart();
    }

    /// Shows the newest output.
    pub fn jump_to_end(&self) {
        self.view.change(Screen::scroll_to_end);
    }

    /// Looks for text, the newest match first. The result comes as `onFind`.
    pub fn find(&self, query: String) {
        self.view.change(|screen| screen.find(&query));
    }

    /// Goes to the next match, older or newer.
    pub fn find_next(&self, older: bool) {
        self.view.change(|screen| screen.find_next(older));
    }

    /// Ends the search.
    pub fn stop_find(&self) {
        self.view.change(Screen::stop_find);
    }
}

/// A terminal of a chat. It draws the screen, scrolls the history, selects and copies, and sends
/// what is typed; the shell runs at the chat's server and goes on when the view is gone.
#[component(methods = TerminalViewApi)]
pub fn TerminalView(props: TerminalViewProps, cx: Scope<TerminalViewEvent>) -> impl IntoElement {
    let view = Rc::new(View::new(props, cx));
    cx.methods(TerminalViewApi { view: view.clone() });
    let colors = computed(Colors::read);

    // Which shell: another chat or terminal under the same view is another one.
    {
        let view = view.clone();
        let laid_out = computed({
            let size = view.size;
            move || size.with(Option::is_some)
        });
        effect(move || {
            let key = Key::new(
                &props.server.get(),
                &props.thread.get(),
                &props.terminal.get(),
            );
            if !laid_out.get() {
                return;
            }
            untracked(|| {
                if let Some(size) = view.size.get_untracked() {
                    view.open(key, props.project.get_untracked().as_deref(), size);
                }
            });
            let view = view.clone();
            cleanup(move || view.close());
        });
    }
    // The output, as it comes.
    {
        let view = view.clone();
        spawn(async move {
            loop {
                view.woken.notified().await;
                view.changed();
            }
        });
    }
    {
        let view = view.clone();
        effect(move || {
            view.changes.get();
            let colors = colors.get();
            view.metrics.with(|_| ());
            untracked(|| view.read(&colors));
        });
    }
    // Another font has other cells.
    {
        let view = view.clone();
        effect(move || {
            view.metrics.with(|_| ());
            untracked(|| {
                view.widths.borrow_mut().clear();
                view.fit();
            });
        });
    }
    {
        let view = view.clone();
        effect(move || {
            if view.focused.get() {
                view.bind_keys();
            }
        });
    }

    let painting = {
        let view = view.clone();
        move || {
            view.frames.get();
            let (width, height) = view.space.get();
            let (focused, scrolling) = (view.focused.get(), view.scrolling.get());
            let link = view.link.get();
            let composing = view.composing.get();
            view.metrics.with(|metrics| {
                paint(
                    &Scene {
                        frame: &view.frame.borrow(),
                        metrics,
                        colors: &colors.get(),
                        width,
                        height,
                        focused,
                        link: link.as_ref(),
                        composing: composing.as_deref(),
                        scrolling,
                    },
                    &mut view.widths.borrow_mut(),
                )
            })
        }
    };

    let on = || view.clone();
    let (layout, press, drag, release, stop) = (on(), on(), on(), on(), on());
    let (hover, leave, middle, wheel) = (on(), on(), on(), on());
    let link = view.link;
    let screen = canvas(painting)
        .absolute()
        .inset_0()
        .cursor(move || {
            if link.with(Option::is_some) {
                Cursor::Pointer
            } else {
                Cursor::Text
            }
        })
        .on_layout(move |frame: &Bounds<Points>| {
            layout.laid_out(frame.size.width.0, frame.size.height.0);
        })
        .claim_touches(TouchClaim::on_start())
        .on_responder_grant(move |event: &ResponderEvent| {
            let at = event.location;
            if touch() {
                press.touched(at.x.0, at.y.0, event.timestamp);
            } else {
                press.press(at.x.0, at.y.0, event.timestamp, event.modifiers);
            }
        })
        .on_responder_move(move |event: &ResponderEvent| {
            let at = event.location;
            drag.swiped(at.x.0, at.y.0, event.timestamp);
            drag.drag(at.x.0, at.y.0, event.modifiers);
        })
        .on_responder_release(move |event: &ResponderEvent| {
            let at = event.location;
            if touch() {
                release.lifted(at.x.0, at.y.0);
            } else {
                release.release(at.x.0, at.y.0, event.modifiers);
            }
        })
        .on_responder_terminate(move |_: &ResponderEvent| stop.stop_drag())
        .on_mouse_move(move |event: &MouseEvent| {
            hover.hover(event.position.x.0, event.position.y.0, event.modifiers);
        })
        .on_mouse_leave(move |_: &MouseEvent| leave.link.set(None))
        .on_aux_click(move |event: &AuxClickEvent| {
            if event.button == AuxClickButton::Middle {
                middle.middle(event.position.x.0, event.position.y.0, event.modifiers);
            }
        })
        .on_wheel(move |event: &WheelEvent| wheel.wheel(event));

    // The keyboard goes to a small view on the cursor, where input methods show their window.
    let (typed, composing, focus, blur) = (on(), on(), on(), on());
    let (caret, metrics) = (view.caret, view.metrics);
    let keys = nsh_core::prelude::view()
        .element_ref(&view.keys)
        .absolute()
        .left(move || Length::from(Points(caret.get().0)))
        .top(move || Length::from(Points(caret.get().1)))
        .w(move || Length::from(Points(metrics.with(|metrics| metrics.cell))))
        .h(move || Length::from(Points(metrics.with(|metrics| metrics.line))))
        .focusable(true)
        .label(move || {
            props
                .accessibility_label
                .get()
                .unwrap_or_else(|| "Terminal".into())
        })
        .on_text_input(move |text: &str| typed.typed(text))
        .on_composition_change(move |now: &Composition| composing.composing(now))
        .on_focus(move || focus.focus(true))
        .on_blur(move || blur.focus(false));

    // The keyboard's view lies under the screen: the mouse finds the screen, and yet the view could
    // be reached, without which Windows gives it no focus.
    nsh_core::prelude::view()
        .overflow_hidden()
        .child(keys)
        .child(screen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keys_of_the_platform_are_not_bound() {
        for os in [Os::Windows, Os::Linux] {
            let kept: Vec<_> = bindings()
                .into_iter()
                .map(|(keys, _)| keys)
                .filter(|keys| !bindable(keys, os))
                .collect();
            assert_eq!(kept, ["ctrl+q", "alt+f4", "f11"], "{os:?}");
        }
    }
}
