//! The tabs of a chat's browser, as the panel lists them, and what it does with them.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use nsh_core::prelude::*;
use vanish_client::contracts::{
    Empty, PreviewAdjustInput, PreviewAdjustInputClear, PreviewAppearancePreference,
    PreviewCloseInput, PreviewListInput, PreviewListResult, PreviewNavStatus, PreviewOpenInput,
    PreviewResizeInput, PreviewRuntime, PreviewSessionSnapshot as Session, PreviewViewportSetting,
    ThreadId, methods,
};
use vanish_client::preview::tabs::{Happened, Mark, Step, Tabs};
use vanish_client::preview::viewport;
use vanish_client::{Feed, FeedEvent, Phase, ServerKey};

use super::sample;
use crate::live::{self, Listeners, Listening};

/// The tab profile of a server that names none.
const DEFAULT_PROFILE: &str = "default";

/// Where a tab stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum BrowserPhase {
    /// Nothing was opened in it.
    #[default]
    Empty,
    Loading,
    Loaded,
    /// The page could not be loaded.
    Failed,
    /// The address was a file, which the browser downloaded instead of showing it.
    File,
}

/// How a page is told to look.
#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum BrowserAppearance {
    /// As the server's computer.
    #[default]
    System,
    Light,
    Dark,
}

impl From<BrowserAppearance> for PreviewAppearancePreference {
    fn from(appearance: BrowserAppearance) -> Self {
        match appearance {
            BrowserAppearance::System => Self::System,
            BrowserAppearance::Light => Self::Light,
            BrowserAppearance::Dark => Self::Dark,
        }
    }
}

impl From<PreviewAppearancePreference> for BrowserAppearance {
    fn from(appearance: PreviewAppearancePreference) -> Self {
        match appearance {
            PreviewAppearancePreference::System => Self::System,
            PreviewAppearancePreference::Light => Self::Light,
            PreviewAppearancePreference::Dark => Self::Dark,
        }
    }
}

/// A page's fixed size, in its own pixels.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserSize {
    pub width: u32,
    pub height: u32,
    /// The device it is the size of; see `Browser.devices`.
    pub device: Option<String>,
}

impl BrowserSize {
    pub fn read(setting: &PreviewViewportSetting) -> Option<Self> {
        let (width, height) = viewport::size(setting)?;
        let device = match setting {
            PreviewViewportSetting::Preset(preset) => Some(preset.preset_id.to_string()),
            _ => None,
        };
        let side = |side: u64| u32::try_from(side).unwrap_or(u32::MAX);
        Some(Self {
            width: side(width),
            height: side(height),
            device,
        })
    }

    /// The setting for a size, or for a page that fills its panel. A device turned on its side
    /// has the sides of the size.
    pub fn setting(size: Option<Self>) -> PreviewViewportSetting {
        let Some(size) = size else {
            return viewport::fill();
        };
        let (width, height) = (u64::from(size.width), u64::from(size.height));
        let device = size.device.and_then(|id| id.parse().ok());
        match device {
            Some(device) => viewport::device(device, width, height),
            None => viewport::freeform(width, height),
        }
    }
}

/// Why a page did not load.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserFailure {
    /// Chromium's number for it, negative.
    pub code: f64,
    /// Its name, such as `ERR_CONNECTION_REFUSED`.
    pub name: String,
    /// The downloaded file, when the address was one.
    pub file: Option<BrowserFile>,
}

/// A file the browser downloaded.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserFile {
    /// Which of the tab's downloads it is.
    pub id: String,
    pub name: String,
}

/// A tab.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserTab {
    pub id: SharedString,
    pub phase: BrowserPhase,
    /// Empty when nothing was opened.
    pub url: SharedString,
    /// The page's own title.
    pub title: SharedString,
    pub failure: Option<BrowserFailure>,
    pub back: bool,
    pub forward: bool,
    /// Null: the page fills its panel.
    pub size: Option<BrowserSize>,
    pub zoom: f64,
    pub appearance: BrowserAppearance,
    /// The profile its logins are kept in.
    pub profile: SharedString,
    /// An agent opened it for itself: it is not shown unless somebody asks.
    pub quiet: bool,
}

impl From<&Session> for BrowserTab {
    fn from(session: &Session) -> Self {
        let (phase, url, title) = match &session.nav_status {
            PreviewNavStatus::Idle(_) => (BrowserPhase::Empty, "", ""),
            PreviewNavStatus::Loading(at) => {
                (BrowserPhase::Loading, at.url.as_str(), at.title.as_str())
            }
            PreviewNavStatus::Success(at) => {
                (BrowserPhase::Loaded, at.url.as_str(), at.title.as_str())
            }
            PreviewNavStatus::LoadFailed(at) => {
                let phase = if at.download.is_some() {
                    BrowserPhase::File
                } else {
                    BrowserPhase::Failed
                };
                (phase, at.url.as_str(), at.title.as_str())
            }
        };
        let failure = match &session.nav_status {
            PreviewNavStatus::LoadFailed(at) => Some(BrowserFailure {
                #[expect(clippy::cast_precision_loss, reason = "Chromium's codes are small")]
                code: at.code as f64,
                name: at.description.clone(),
                file: at.download.as_ref().map(|file| BrowserFile {
                    id: file.id.clone(),
                    name: file.file_name.clone(),
                }),
            }),
            _ => None,
        };
        let shared = |text: &str| SharedString::from(text.to_owned());
        Self {
            id: shared(&session.tab_id),
            phase,
            url: shared(url),
            title: shared(title),
            failure,
            back: session.can_go_back,
            forward: session.can_go_forward,
            size: session.viewport.as_ref().and_then(BrowserSize::read),
            zoom: session.zoom_factor.unwrap_or(1.0),
            appearance: session.color_scheme.map(Into::into).unwrap_or_default(),
            profile: shared(session.profile_id.as_deref().unwrap_or(DEFAULT_PROFILE)),
            quiet: session.reveal == Some(false),
        }
    }
}

/// The tabs of a chat.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct BrowserTabList {
    /// The server answered.
    pub ready: bool,
    /// The tabs are as the server has them now, not as they were when the chat was left.
    pub current: bool,
    /// Why it did not.
    pub error: Option<String>,
    /// In the order they were opened.
    pub tabs: Vec<BrowserTab>,
}

/// A tab the user should see.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserReveal {
    pub tab: String,
    /// It may take the place of what the panel shows.
    pub force: bool,
}

/// A tab that is gone.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserClosed {
    pub tab: String,
    /// The tab it was opened from, while that one is there.
    pub opener: Option<String>,
}

/// What happened to the tabs, besides that they read differently.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct BrowserNews {
    pub revealed: Vec<BrowserReveal>,
    pub closed: Vec<BrowserClosed>,
}

impl From<Happened> for BrowserNews {
    fn from(happened: Happened) -> Self {
        let revealed = happened.revealed.into_iter().map(|tab| BrowserReveal {
            tab: tab.tab,
            force: tab.force,
        });
        let closed = happened.closed.into_iter().map(|tab| BrowserClosed {
            tab: tab.tab,
            opener: tab.opener,
        });
        Self {
            revealed: revealed.collect(),
            closed: closed.collect(),
        }
    }
}

/// How a new tab starts. What is null is as the server has it.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct BrowserStart {
    pub url: Option<String>,
    pub size: Option<BrowserSize>,
    pub zoom: Option<f64>,
    pub appearance: Option<BrowserAppearance>,
    pub profile: Option<String>,
    /// Every client shows it, as for a link opened in a chat.
    pub reveal: bool,
}

/// What the panel changes about a tab.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct BrowserAdjustment {
    pub zoom: Option<f64>,
    pub appearance: Option<BrowserAppearance>,
    /// Load the page again without what was kept of it.
    pub hard_reload: Option<bool>,
    pub clear: Option<BrowserClear>,
}

/// What of a profile is forgotten.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum BrowserClear {
    Cookies,
    Cache,
}

thread_local! {
    /// The chats with invented tabs.
    static SAMPLES: RefCell<Vec<Weak<Shared>>> = const { RefCell::new(Vec::new()) };
    /// The tabs of chats that were on screen, the last one left at the end. A chat that comes
    /// back shows them at once, and what agents opened meanwhile is new to it.
    static LEFT: RefCell<Vec<Rc<Shared>>> = const { RefCell::new(Vec::new()) };
    /// How far each server was when the app first reached it.
    static REACHED: RefCell<HashMap<ServerKey, Mark>> = RefCell::default();
    /// How far each chat was seen, by its server and its thread.
    static SEEN: RefCell<HashMap<(ServerKey, String), Mark>> = RefCell::default();
}

/// Asks every server once how far it is. What agents show after that is new to a chat, also one
/// that was not on screen yet.
pub fn reach_servers() -> Listening {
    live::listen(|client, changes| {
        for (server, changes) in &changes.servers {
            let connected = || {
                let connection = client.connection(server);
                connection.is_some_and(|connection| connection.phase == Phase::Connected)
            };
            let known = || REACHED.with_borrow(|reached| reached.contains_key(server));
            // The answer is asked for its number alone, so no chat has to have the name.
            let Ok(thread_id) = ThreadId::new("none") else {
                return;
            };
            if !changes.connection || known() || !connected() {
                continue;
            }
            let server = server.clone();
            drop(live::keep_running(async move {
                let input = PreviewListInput { thread_id };
                let asked = server.clone();
                let answer =
                    live::command(|client| client.call::<methods::PreviewList>(asked, &input));
                // A server that does not say has no news of that kind.
                if let Ok(list) = answer.await {
                    REACHED.with_borrow_mut(|reached| {
                        reached.entry(server).or_insert_with(|| Mark::from(&list));
                    });
                }
            }));
        }
    })
}

/// How many chats are remembered.
const LEFT_CHATS: usize = 32;

/// Shows an address in an invented tab.
pub fn go_sample(tab: &str, url: &str) {
    let chats =
        SAMPLES.with_borrow(|chats| chats.iter().filter_map(Weak::upgrade).collect::<Vec<_>>());
    for chat in chats {
        // Only the chat that has the tab finds it.
        let _ = chat.sampled(tab, |session| sample::go(session, Some(url)));
    }
}

struct Shared {
    server: ServerKey,
    thread: String,
    tabs: RefCell<Tabs>,
    error: RefCell<Option<String>>,
    listeners: Listeners<BrowserNews>,
    /// What the listeners heard last.
    told: RefCell<Option<BrowserTabList>>,
    following: RefCell<Option<Listening>>,
    /// The list was asked for and did not come yet.
    asking: Cell<bool>,
    /// It is needed anew by then.
    again: Cell<bool>,
}

/// The tabs of a chat's browser. It follows them once somebody listens.
#[class]
pub struct BrowserTabs(Rc<Shared>);

#[class]
impl BrowserTabs {
    /// Those of one chat of a server.
    pub fn new(server: String, thread: String) -> Self {
        let left = LEFT.with_borrow_mut(|left| {
            let of_chat =
                |chat: &Rc<Shared>| chat.server.as_str() == server && chat.thread == thread;
            let at = left.iter().position(of_chat)?;
            Some(left.remove(at))
        });
        if let Some(left) = left {
            return Self(left);
        }
        let tabs = Tabs::new(thread.clone());
        Self(Rc::new(Shared {
            server: ServerKey::new(server),
            thread,
            tabs: RefCell::new(tabs),
            error: RefCell::default(),
            listeners: Listeners::default(),
            told: RefCell::default(),
            following: RefCell::default(),
            asking: Cell::new(false),
            again: Cell::new(false),
        }))
    }

    /// The tabs as they are now.
    pub fn now(&self) -> BrowserTabList {
        self.0.now()
    }

    /// Hears that they changed, and which of them should be shown or are gone.
    pub fn on_change(&self, #[args(news)] listener: Callback<BrowserNews>) -> Stop {
        self.0.follow();
        let id = self.0.listeners.add(listener);
        let shared = Rc::downgrade(&self.0);
        Stop::new(move || {
            if let Some(shared) = shared.upgrade() {
                shared.listeners.remove(id);
                shared.leave();
            }
        })
    }

    /// Asks for the tabs again after an error.
    pub fn retry(&self) {
        self.0.ask();
    }

    /// Opens a tab and tells its id.
    pub async fn open(this: Instance<Self>, start: BrowserStart) -> Result<String, String> {
        let shared = this.with(|tabs| tabs.0.clone());
        let input = PreviewOpenInput {
            thread_id: shared.thread()?,
            url: start.url,
            viewport: start.size.map(|size| BrowserSize::setting(Some(size))),
            profile_id: start.profile,
            runtime: Some(PreviewRuntime::Server),
            color_scheme: start.appearance.map(Into::into),
            zoom_factor: start.zoom,
            reveal: start.reveal.then_some(true),
        };
        let opened = if live::client().is_none() {
            sample::open(&shared.thread, &input)
        } else {
            let server = shared.server.clone();
            live::command(|client| client.call::<methods::PreviewOpen>(server, &input)).await?
        };
        let id = opened.tab_id.clone();
        shared.put(opened);
        Ok(id)
    }

    /// Gives a tab a fixed size, or none so that it fills its panel.
    pub async fn resize(
        this: Instance<Self>,
        tab: String,
        size: Option<BrowserSize>,
    ) -> Result<(), String> {
        let shared = this.with(|tabs| tabs.0.clone());
        let input = PreviewResizeInput {
            thread_id: shared.thread()?,
            tab_id: tab,
            viewport: BrowserSize::setting(size),
        };
        if live::client().is_none() {
            return shared.sampled(&input.tab_id, |tab| {
                tab.viewport = Some(input.viewport.clone())
            });
        }
        let server = shared.server.clone();
        let changed =
            live::command(|client| client.call::<methods::PreviewResize>(server, &input)).await?;
        shared.put(changed);
        Ok(())
    }

    /// Changes how a tab shows its page, loads it anew, or forgets what its profile kept.
    pub async fn adjust(
        this: Instance<Self>,
        tab: String,
        change: BrowserAdjustment,
    ) -> Result<(), String> {
        let shared = this.with(|tabs| tabs.0.clone());
        let input = PreviewAdjustInput {
            thread_id: shared.thread()?,
            tab_id: tab,
            color_scheme: change.appearance.map(Into::into),
            zoom_factor: change.zoom,
            hard_reload: change.hard_reload,
            clear: change.clear.map(|what| match what {
                BrowserClear::Cookies => PreviewAdjustInputClear::Cookies,
                BrowserClear::Cache => PreviewAdjustInputClear::Cache,
            }),
        };
        if live::client().is_none() {
            return shared.sampled(&input.tab_id, |tab| {
                tab.color_scheme = input.color_scheme.or(tab.color_scheme);
                tab.zoom_factor = input.zoom_factor.or(tab.zoom_factor);
            });
        }
        let server = shared.server.clone();
        let changed =
            live::command(|client| client.call::<methods::PreviewAdjust>(server, &input)).await?;
        shared.put(changed);
        Ok(())
    }

    /// Closes a tab. It is out of the list at once, and back in it if the server refuses.
    pub async fn close(this: Instance<Self>, tab: String) -> Result<(), String> {
        let shared = this.with(|tabs| tabs.0.clone());
        shared.tabs.borrow_mut().begin_close(&tab);
        shared.changed(BrowserNews::default());
        if live::client().is_none() {
            return Ok(());
        }
        let input = PreviewCloseInput {
            thread_id: shared.thread()?,
            tab_id: Some(tab.clone()),
        };
        let server = shared.server.clone();
        let closed =
            live::command(|client| client.call::<methods::PreviewClose>(server, &input)).await;
        if closed.is_err() {
            shared.tabs.borrow_mut().cancel_close(&tab);
            shared.changed(BrowserNews::default());
        }
        closed
    }
}

impl Shared {
    fn thread(&self) -> Result<ThreadId, String> {
        ThreadId::new(self.thread.as_str()).map_err(|error| error.to_string())
    }

    fn key(&self) -> (ServerKey, String) {
        (self.server.clone(), self.thread.clone())
    }

    fn now(&self) -> BrowserTabList {
        let tabs = self.tabs.borrow();
        BrowserTabList {
            ready: tabs.is_listed(),
            current: tabs.is_current(),
            error: self.error.borrow().clone(),
            tabs: tabs.all().map(BrowserTab::from).collect(),
        }
    }

    /// Tells the listeners when there is something to tell.
    fn changed(&self, news: BrowserNews) {
        let now = self.now();
        let same = self.told.borrow().as_ref() == Some(&now);
        if same && news == BrowserNews::default() {
            return;
        }
        self.told.replace(Some(now));
        self.listeners.post(&news);
    }

    fn put(&self, session: Session) {
        self.tabs.borrow_mut().put(session);
        self.changed(BrowserNews::default());
    }

    /// Changes an invented tab.
    fn sampled(&self, tab: &str, change: impl FnOnce(&mut Session)) -> Result<(), String> {
        let found = self
            .tabs
            .borrow()
            .all()
            .find(|held| held.tab_id == tab)
            .cloned();
        let mut session = found.ok_or("This tab is closed.")?;
        change(&mut session);
        self.put(session);
        Ok(())
    }

    /// Hears the server's events, and asks for the list once.
    fn follow(self: &Rc<Self>) {
        if self.following.borrow().is_some() {
            return;
        }
        let Some(client) = live::client() else {
            if !self.tabs.borrow().is_listed() {
                self.tabs.borrow_mut().list(sample::tabs(), None);
                SAMPLES.with_borrow_mut(|chats| {
                    chats.retain(|chat| chat.strong_count() > 0);
                    chats.push(Rc::downgrade(self));
                });
            }
            return;
        };
        let input = Empty::default();
        let feed = client.watch::<methods::SubscribePreviewEvents>(self.server.clone(), &input);
        let feed: RefCell<Feed<_>> = RefCell::new(feed);
        let me = Rc::downgrade(self);
        let server = self.server.clone();
        let listening = live::listen(move |_, changes| {
            let Some(me) = me.upgrade() else {
                return;
            };
            let connected = changes
                .servers
                .get(&server)
                .is_some_and(|changes| changes.connection);
            let mut feed = feed.borrow_mut();
            let mut ask = connected && me.error.borrow().is_some();
            while let Some(event) = feed.try_next() {
                match event {
                    FeedEvent::Value(event) => {
                        let step = me.tabs.borrow_mut().event(event);
                        ask |= me.take(step);
                    }
                    FeedEvent::Restarted => {
                        me.tabs.borrow_mut().disconnected();
                        ask = true;
                    }
                    FeedEvent::Failed(error) => {
                        me.error.replace(Some(error.to_string()));
                        me.changed(BrowserNews::default());
                    }
                }
            }
            if ask {
                me.ask();
            }
        });
        self.following.replace(Some(listening));
        self.ask();
    }

    /// Nobody listens any more: the tabs stay as they are until somebody does.
    fn leave(self: &Rc<Self>) {
        if !self.listeners.is_empty() || self.following.take().is_none() {
            return;
        }
        self.tabs.borrow_mut().disconnected();
        LEFT.with_borrow_mut(|left| {
            // It may have been on screen in two windows.
            left.retain(|chat| chat.server != self.server || chat.thread != self.thread);
            if left.len() == LEFT_CHATS {
                left.remove(0);
            }
            left.push(self.clone());
        });
    }

    /// Whether the list has to be asked for.
    fn take(&self, step: Step) -> bool {
        match step {
            Step::Nothing => false,
            Step::Changed(happened) => {
                if let Some(mark) = self.tabs.borrow().mark() {
                    SEEN.with_borrow_mut(|seen| seen.insert(self.key(), mark));
                }
                self.changed(happened.into());
                false
            }
            Step::Ask => true,
        }
    }

    fn ask(self: &Rc<Self>) {
        let Ok(thread_id) = self.thread() else {
            return;
        };
        if live::client().is_none() {
            return;
        }
        if self.asking.replace(true) {
            // What was asked before may be from before the connection was lost.
            self.again.set(true);
            return;
        }
        let input = PreviewListInput { thread_id };
        let server = self.server.clone();
        let me = Rc::downgrade(self);
        // An answer without anybody waiting for it is dropped with the instance.
        drop(live::keep_running(async move {
            let answer =
                live::command(|client| client.call::<methods::PreviewList>(server, &input)).await;
            if let Some(me) = me.upgrade() {
                me.answered(answer);
            }
        }));
    }

    fn answered(self: &Rc<Self>, answer: Result<PreviewListResult, String>) {
        self.asking.set(false);
        let again = self.again.replace(false);
        if self.following.borrow().is_none() {
            // What it tells is news for whoever listens next.
            return;
        }
        if again {
            return self.ask();
        }
        match answer {
            Ok(list) => {
                self.error.replace(None);
                let seen = SEEN.with_borrow(|seen| seen.get(&self.key()).cloned());
                let reached = || REACHED.with_borrow(|reached| reached.get(&self.server).cloned());
                let since = seen.or_else(reached);
                let step = self.tabs.borrow_mut().list(list, since.as_ref());
                if self.take(step) {
                    self.ask();
                }
            }
            Err(error) => {
                self.error.replace(Some(error));
                self.changed(BrowserNews::default());
            }
        }
    }
}
