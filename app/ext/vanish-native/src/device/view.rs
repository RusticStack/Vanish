//! The view of one device's screen: it draws the pictures the server sends, and sends what the
//! mouse, fingers and the keyboard do.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use nsh_core::element::{Composition, ImageSrc, Lifecycle, clipboard_text, os};
use nsh_core::keymap::Keystroke;
use nsh_core::prelude::*;
use nsh_core::{KeyCapture, KeyEvent, PointerType, TouchEvent, TouchPhase};
use tokio::sync::Notify;
use vanish_client::ServerKey;
use vanish_client::device::wire::{Button, FromViewer};
use vanish_client::device::{self, DeviceScreen, Fingers, ScreenLink, ScreenState};
use vanish_client::preview::{KeyPress, Modifiers, Picture, Point, Shown};

use super::sample;
use crate::live;
use crate::preview::memory::FewPictures;

/// Points a line of the wheel has on a trackpad.
const LINE: f64 = 16.0;
/// The mouse is the first finger, those of a touch screen come after it.
const MOUSE: u8 = 0;
const MOST_FINGERS: usize = 9;

/// How the screen is reached.
#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum DeviceLink {
    #[default]
    Connecting,
    Live,
    /// There is no such device any more, or devices are switched off.
    Gone,
    /// It shows nothing now.
    Unavailable,
}

/// A device's screen as its viewer has it, without its picture.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct DeviceScreenState {
    pub link: DeviceLink,
    /// Why there is no screen, or why its pictures pause.
    pub message: Option<String>,
    /// There is a picture.
    pub drawn: bool,
    /// The first picture takes longer than usual.
    pub late: bool,
    /// The screen's width by its height, as it is turned now.
    pub ratio: Option<f64>,
}

/// The buttons of a device.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum DeviceButton {
    Home,
    Back,
    Recents,
    Power,
    VolumeUp,
    VolumeDown,
}

/// The props of [`DeviceScreenView`].
#[derive(Clone, Copy, PartialEq, Props)]
pub struct DeviceScreenViewProps {
    /// The server the device belongs to.
    #[prop(default)]
    pub server: Prop<SharedString>,
    /// Which device.
    #[prop(default)]
    pub device: Prop<SharedString>,
    /// Its name, for screen readers.
    #[prop(default)]
    pub name: Prop<SharedString>,
}

/// The events of [`DeviceScreenView`].
#[derive(Debug, Clone, PartialEq, Event)]
pub enum DeviceScreenViewEvent {
    /// Something about the screen is different.
    #[args(event)]
    State(DeviceScreenState),
    /// The keys that leave the screen were pressed.
    Leave,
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
    cx: Scope<DeviceScreenViewEvent>,
    owner: Owner,
    /// Runs when the server sent something.
    woken: Arc<Notify>,
    screen: RefCell<Option<Rc<DeviceScreen>>>,
    /// The size of the view.
    space: Cell<(f64, f64)>,
    /// The size of the picture.
    size: Cell<(f64, f64)>,
    pictures: Signal<Pictures>,
    /// Which picture is shown.
    number: Cell<Option<u64>>,
    /// What TSX heard last.
    told: RefCell<Option<DeviceScreenState>>,
    keys: ElementRef,
    /// Where input methods show their window: the last click.
    caret: Signal<(f32, f32)>,
    fingers: RefCell<Fingers>,
    /// The fingers of a touch screen by their place in the list.
    touches: RefCell<[Option<u32>; MOST_FINGERS]>,
    /// The press going on is a finger's.
    touch: Cell<bool>,
    /// The text that follows the key that was just sent with it.
    follows: RefCell<Option<String>>,
    _few: FewPictures,
}

fn point(x: Points, y: Points) -> Point {
    Point {
        x: f64::from(x.0),
        y: f64::from(y.0),
    }
}

/// Nothing to see.
fn blank() -> Pictures {
    Pictures {
        now: ImageSrc::rgba(1, 1, [0; 4]),
        before: ImageSrc::rgba(1, 1, [0; 4]),
    }
}

/// The keys that would do something in the app if the device did not take them.
fn device_keys() -> KeyCapture {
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
    let with = ["", "shift+"];
    KeyCapture::keys(KEYS.into_iter().flat_map(|key| {
        with.into_iter()
            .filter_map(move |held| Keystroke::parse(&format!("{held}{key}"), os()).ok())
    }))
}

impl View {
    fn new(cx: Scope<DeviceScreenViewEvent>) -> Self {
        Self {
            cx,
            owner: Owner::current(),
            woken: Arc::new(Notify::new()),
            screen: RefCell::default(),
            space: Cell::default(),
            size: Cell::default(),
            pictures: signal(blank()),
            number: Cell::new(None),
            told: RefCell::default(),
            keys: element_ref(),
            caret: signal((0.0, 0.0)),
            fingers: RefCell::default(),
            touches: RefCell::default(),
            touch: Cell::new(false),
            follows: RefCell::default(),
            _few: FewPictures::new(),
        }
    }

    fn screen(&self) -> Option<Rc<DeviceScreen>> {
        self.screen.borrow().clone()
    }

    fn open(&self, server: &str, device: &str) {
        let Some(client) = live::client() else {
            return self.show_sample(device);
        };
        let screen = client.device_screen(ServerKey::new(server), device.to_owned());
        self.screen.replace(Some(Rc::new(screen)));
        self.start();
    }

    fn start(&self) {
        let Some(screen) = self.screen() else {
            return;
        };
        let woken = self.woken.clone();
        screen.show(move || woken.notify_one());
        self.measure();
        self.read();
    }

    fn close(&self) {
        self.release();
        if let Some(screen) = self.screen.take() {
            screen.hide();
        }
        self.number.set(None);
        self.told.replace(None);
        self.pictures.set(blank());
    }

    /// The screen of an invented device.
    fn show_sample(&self, device: &str) {
        let (state, picture) = sample::screen(device);
        if let Some(picture) = picture {
            self.draw(picture);
        }
        self.tell(DeviceScreenState {
            drawn: self.number.get().is_some(),
            ratio: self.ratio(),
            ..state
        });
    }

    fn shown(&self) -> Shown {
        Shown {
            view: self.space.get(),
            page: self.size.get(),
        }
    }

    fn ratio(&self) -> Option<f64> {
        let (width, height) = self.size.get();
        (height > 0.0).then(|| width / height)
    }

    fn draw(&self, picture: Arc<Picture>) {
        if self.number.get() == Some(picture.number) {
            return;
        }
        self.number.set(Some(picture.number));
        let (width, height) = (picture.width, picture.height);
        self.size.set((f64::from(width), f64::from(height)));
        let now = ImageSrc::rgba(width, height, Pixels(picture));
        self.pictures.update(|pictures| {
            pictures.before = std::mem::replace(&mut pictures.now, now);
        });
    }

    /// Reads what the server sent, and tells TSX what is different.
    fn read(&self) {
        let Some(screen) = self.screen() else {
            return;
        };
        let ScreenState {
            link,
            waiting,
            late,
        } = screen.take();
        if let Some(picture) = screen.picture() {
            self.draw(picture);
        }
        let (link, message) = match link {
            ScreenLink::Connecting => (DeviceLink::Connecting, None),
            ScreenLink::Live => (DeviceLink::Live, waiting),
            ScreenLink::Gone(why) => (DeviceLink::Gone, Some(why)),
            ScreenLink::Unavailable(why) => (DeviceLink::Unavailable, Some(why)),
        };
        if link != DeviceLink::Live {
            // They are lifted at the server with the connection.
            self.fingers.borrow_mut().release();
        }
        self.tell(DeviceScreenState {
            link,
            message,
            drawn: self.number.get().is_some(),
            late,
            ratio: self.ratio(),
        });
    }

    fn tell(&self, state: DeviceScreenState) {
        if self.told.borrow().as_ref() == Some(&state) {
            return;
        }
        self.told.replace(Some(state.clone()));
        self.cx.emit(DeviceScreenViewEvent::State(state));
    }

    fn send(&self, message: Option<FromViewer>) {
        if let (Some(screen), Some(message)) = (self.screen(), message) {
            screen.send(message);
        }
    }

    // The size.

    fn laid_out(&self, width: f32, height: f32) {
        self.space.set((f64::from(width), f64::from(height)));
        self.measure();
    }

    fn measure(&self) {
        if let Some(screen) = self.screen() {
            let scale = untracked(pixel_ratio);
            screen.resize(self.space.get(), f64::from(scale));
        }
    }

    // The mouse and the fingers.

    fn take_keyboard(&self, at: Point) {
        #[expect(clippy::cast_possible_truncation, reason = "a place in the view")]
        self.caret.set((at.x as f32, at.y as f32));
        self.keys.focus();
    }

    fn press(&self, event: &ResponderEvent) {
        if self.touch.get() {
            return;
        }
        let at = point(event.location.x, event.location.y);
        let down = self.fingers.borrow_mut().down(&self.shown(), at, MOUSE);
        if down.is_some() {
            self.take_keyboard(at);
        }
        self.send(down);
    }

    fn drag(&self, event: &ResponderEvent) {
        let at = point(event.location.x, event.location.y);
        let moved = self.fingers.borrow_mut().moved(&self.shown(), at, MOUSE);
        self.send(moved);
    }

    fn lift(&self, event: &ResponderEvent) {
        let at = point(event.location.x, event.location.y);
        let up = self.fingers.borrow_mut().up(&self.shown(), at, MOUSE);
        self.send(up);
    }

    /// Every finger of a touch screen is one on the device.
    fn touched(&self, event: &TouchEvent) {
        let of_finger = |kind| kind != PointerType::Mouse;
        let mut points = event
            .points
            .iter()
            .filter(|point| of_finger(point.pointer_type));
        if event.phase == TouchPhase::Start {
            self.touch.set(points.clone().next().is_some());
        }
        if event.phase == TouchPhase::Cancel {
            return self.release();
        }
        for touch in points.by_ref().filter(|point| point.changed) {
            let mut touches = self.touches.borrow_mut();
            let known = touches.iter().position(|held| *held == Some(touch.id));
            let free = || touches.iter().position(Option::is_none);
            let slot = match event.phase {
                TouchPhase::Start => known.or_else(free),
                _ => known,
            };
            let Some(slot) = slot else {
                continue;
            };
            #[expect(clippy::cast_possible_truncation, reason = "there are few fingers")]
            let finger = slot as u8 + 1;
            let at = point(touch.location.x, touch.location.y);
            let shown = self.shown();
            let mut fingers = self.fingers.borrow_mut();
            let message = match event.phase {
                TouchPhase::Start => {
                    touches[slot] = Some(touch.id);
                    fingers.down(&shown, at, finger)
                }
                TouchPhase::Move => fingers.moved(&shown, at, finger),
                _ => {
                    touches[slot] = None;
                    fingers.up(&shown, at, finger)
                }
            };
            self.send(message);
        }
    }

    fn wheel(&self, event: &WheelEvent) {
        let lines = match event.delta {
            WheelDelta::Lines(lines) => Point {
                x: f64::from(lines.x),
                y: f64::from(lines.y),
            },
            WheelDelta::Points(points) => Point {
                x: f64::from(points.x.0) / LINE,
                y: f64::from(points.y.0) / LINE,
            },
        };
        let at = point(event.position.x, event.position.y);
        self.send(device::scroll(&self.shown(), at, lines));
    }

    /// Lifts every finger.
    fn release(&self) {
        *self.touches.borrow_mut() = [None; MOST_FINGERS];
        let messages = self.fingers.borrow_mut().release();
        for message in messages {
            self.send(Some(message));
        }
    }

    // The keyboard.

    fn key(self: &Rc<Self>, event: &KeyEvent) {
        self.follows.replace(None);
        if event.is_composing {
            return;
        }
        let held = event.modifiers;
        let key = event.key.as_str();
        if key == "Escape" && held.shift {
            self.keys.blur();
            self.cx.emit(DeviceScreenViewEvent::Leave);
            return;
        }
        // A character of a third level is text: Control and Alt are held to type it.
        let shortcut = (held.ctrl || held.cmd) && !held.alt_graph;
        if (shortcut && key.eq_ignore_ascii_case("v")) || (held.shift && key == "Insert") {
            return self.paste();
        }
        // Taken from the app, so that no text may follow it.
        if key == " " && !shortcut {
            self.follows.replace(Some(key.to_owned()));
            return self.write(key.to_owned());
        }
        self.send(device::key(&KeyPress {
            key: key.to_owned(),
            code: String::new(),
            modifiers: Modifiers {
                alt: held.alt,
                control: shortcut,
                meta: false,
                shift: held.shift,
            },
        }));
    }

    fn typed(&self, text: &str) {
        if self.follows.take().as_deref() != Some(text) {
            self.write(text.to_owned());
        }
    }

    fn write(&self, text: String) {
        if !text.is_empty() {
            self.send(Some(FromViewer::Text { text }));
        }
    }

    fn paste(self: &Rc<Self>) {
        let view = self.clone();
        self.owner.run(|| {
            let text = clipboard_text();
            drop(live::keep_running(async move { view.write(text.await) }));
        });
    }
}

/// The methods of a [`DeviceScreenView`]'s ref.
pub struct DeviceScreenViewApi {
    view: Rc<View>,
}

#[methods]
impl DeviceScreenViewApi {
    /// Gives the device the keyboard.
    pub fn focus(&self) {
        self.view.keys.focus();
    }

    /// Presses a button of the device.
    pub fn press(&self, button: DeviceButton) {
        let button = match button {
            DeviceButton::Home => Button::Home,
            DeviceButton::Back => Button::Back,
            DeviceButton::Recents => Button::Recents,
            DeviceButton::Power => Button::Power,
            DeviceButton::VolumeUp => Button::VolumeUp,
            DeviceButton::VolumeDown => Button::VolumeDown,
        };
        self.view.send(Some(FromViewer::Button { button }));
    }

    /// Connects again after the screen was not there.
    pub fn retry(&self) {
        if let Some(screen) = self.view.screen() {
            screen.hide();
            self.view.start();
        }
    }
}

/// The screen of an Android device. It draws the screen as the server sends it, and the mouse, the
/// fingers and the keyboard go to it.
#[component(methods = DeviceScreenViewApi)]
pub fn DeviceScreenView(
    props: DeviceScreenViewProps,
    cx: Scope<DeviceScreenViewEvent>,
) -> impl IntoElement {
    let view = Rc::new(View::new(cx));
    cx.methods(DeviceScreenViewApi { view: view.clone() });

    // Which screen: another device under the same view is another one.
    {
        let view = view.clone();
        effect(move || {
            let (server, device) = (props.server.get(), props.device.get());
            untracked(|| view.open(&server, &device));
            let view = view.clone();
            cleanup(move || view.close());
        });
    }
    // The screen, as it comes.
    {
        let view = view.clone();
        spawn(async move {
            loop {
                view.woken.notified().await;
                view.read();
            }
        });
    }
    // Another monitor has other pixels.
    {
        let view = view.clone();
        effect(move || {
            pixel_ratio();
            untracked(|| view.measure());
        });
    }
    // A finger that lifts in another window is never heard of.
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
    let (touch, back, wheel) = (on(), on(), on());
    let pictures = view.pictures;
    let label = move || SharedString::from(format!("Screen of {}", props.name.get()));
    let screen = nsh_core::prelude::view()
        .absolute()
        .inset_0()
        .role(AccessibilityRole::Image)
        .label(label)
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
        .on_touch(move |event: &TouchEvent| touch.touched(event))
        .claim_touches(TouchClaim::on_start())
        .on_responder_grant(move |event: &ResponderEvent| press.press(event))
        .on_responder_move(move |event: &ResponderEvent| drag.drag(event))
        .on_responder_release(move |event: &ResponderEvent| lift.lift(event))
        .on_responder_terminate(move |_: &ResponderEvent| stop.release())
        .on_aux_click(move |event: &AuxClickEvent| {
            if event.button == AuxClickButton::Back {
                let button = Button::Back;
                back.send(Some(FromViewer::Button { button }));
            }
        })
        .on_wheel(move |event: &WheelEvent| wheel.wheel(event));

    // The keyboard goes to a small view at the last click, where input methods show their window.
    // It lies under the screen: to one the pointer can never reach, Windows gives no keyboard.
    let (down, typed) = (on(), on());
    let caret = view.caret;
    let keys = nsh_core::prelude::view()
        .element_ref(&view.keys)
        .absolute()
        .left(move || Length::from(Points(caret.get().0)))
        .top(move || Length::from(Points(caret.get().1)))
        .w(Points(1.0))
        .h(Points(16.0))
        .focusable(true)
        .capture_keys(device_keys())
        .label(move || SharedString::from(format!("Keyboard of {}", props.name.get())))
        .accessibility_description("Press Shift+Escape to leave the device.")
        .on_key_down(move |event: &KeyEvent| down.key(event))
        .on_text_input(move |text: &str| typed.typed(text))
        .on_composition_change(|_: &Composition| {});

    nsh_core::prelude::view()
        .overflow_hidden()
        .child(keys)
        .child(screen)
}
