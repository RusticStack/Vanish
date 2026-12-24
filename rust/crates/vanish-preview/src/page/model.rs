//! What is known of a page. Only the reading thread changes it with the browser's events, so it is
//! always as the browser was after the last of them.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use tokio::sync::{OnceCell, watch};

use super::{Dialog, Size};
use crate::cdp::{CdpError, Session};

/// Enough for whoever started a navigation to find it among those of a page that never rests.
const KEPT_NAVIGATIONS: usize = 128;
/// Requests that never end, such as those of a page that leaks them, must not pile up.
const KEPT_REQUESTS: usize = 2_000;

/// A frame, across its documents and processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FrameKey(pub(crate) u64);

pub(crate) const MAIN: FrameKey = FrameKey(0);

/// Whose globals a script sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum World {
    /// The page's own.
    Main,
    /// Ours, out of the page's reach.
    Own,
}

/// The document one world of a frame belongs to.
pub(crate) struct Context {
    pub(crate) id: i64,
    pub(crate) session: Session,
    pub(crate) frame: FrameKey,
    pub(crate) world: World,
    pub(crate) seq: u32,
    pub(crate) gone: watch::Sender<bool>,
    pub(crate) bridge: OnceCell<Arc<str>>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Lifecycle {
    pub(crate) interactive: bool,
    pub(crate) loaded: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Pending {
    pub(crate) document: Option<Arc<str>>,
    pub(crate) request: Option<Arc<str>>,
}

/// One end of a navigation of the main frame.
#[derive(Debug, Clone)]
pub(crate) struct Navigation {
    pub(crate) url: String,
    pub(crate) document: Option<Arc<str>>,
    pub(crate) same_document: bool,
    pub(crate) error: Option<String>,
}

pub(crate) struct FrameData {
    pub(crate) id: Arc<str>,
    pub(crate) parent: Option<FrameKey>,
    pub(crate) children: Vec<FrameKey>,
    /// The number in the frame's element references.
    pub(crate) seq: u32,
    pub(crate) url: String,
    pub(crate) pending: Option<Pending>,
    pub(crate) lifecycle: Lifecycle,
    pub(crate) main: Option<Arc<Context>>,
    pub(crate) own: Option<Arc<Context>>,
}

pub(crate) struct Target {
    pub(crate) session: Session,
    /// The frame is back in its parent's process, and this session is about to end.
    pub(crate) swapped_in: bool,
    pub(crate) contexts: HashMap<i64, (FrameKey, World)>,
}

#[derive(Clone)]
pub(crate) struct OpenDialog {
    pub(crate) kind: String,
    pub(crate) message: String,
    pub(crate) default_value: String,
    pub(crate) session: Session,
}

#[derive(Debug, Clone)]
pub(crate) struct Request {
    pub(crate) url: String,
    pub(crate) method: String,
    pub(crate) navigation: Option<Arc<str>>,
    pub(crate) frame: Option<FrameKey>,
    /// Counts the main frame's navigations by request.
    pub(crate) number: u64,
    pub(crate) status: Option<u16>,
}

pub(crate) struct Model {
    pub(crate) frames: HashMap<FrameKey, FrameData>,
    pub(crate) by_id: HashMap<Arc<str>, FrameKey>,
    pub(crate) targets: HashMap<Arc<str>, Target>,
    /// Sessions of workers, by session.
    pub(crate) workers: HashSet<Arc<str>>,
    pub(crate) dialog: Option<OpenDialog>,
    /// Whether an action still waits for a navigation it started.
    pub(crate) barriers: HashMap<u64, bool>,
    pub(crate) viewport: Size,
    pub(crate) zoom: f64,
    /// The document whose next title is waited for, and the title it has.
    pub(crate) title_watch: Option<(Arc<Context>, String)>,
    pub(crate) closed: Option<CdpError>,
    pub(crate) navigations: u64,
    pub(crate) requests: HashMap<Arc<str>, Request>,
    /// How often the main frame asked for a document.
    pub(crate) numbered: u64,
    pub(crate) color_scheme: Option<String>,
    /// File choosers are offered to us instead of being ignored.
    pub(crate) intercept_files: bool,
    order: VecDeque<Arc<str>>,
    log: VecDeque<Navigation>,
    next_frame: u64,
    next_seq: u32,
}

impl OpenDialog {
    pub(crate) fn shown(&self) -> Dialog<'_> {
        Dialog {
            kind: &self.kind,
            message: &self.message,
            default_value: &self.default_value,
        }
    }
}

impl FrameData {
    fn new(id: Arc<str>, parent: Option<FrameKey>, seq: u32) -> Self {
        Self {
            id,
            parent,
            children: Vec::new(),
            seq,
            url: String::new(),
            pending: None,
            lifecycle: Lifecycle::default(),
            main: None,
            own: None,
        }
    }

    pub(crate) fn context(&self, world: World) -> Option<&Arc<Context>> {
        match world {
            World::Main => self.main.as_ref(),
            World::Own => self.own.as_ref(),
        }
    }

    pub(crate) fn set_context(&mut self, world: World, context: Option<Arc<Context>>) {
        let slot = match world {
            World::Main => &mut self.main,
            World::Own => &mut self.own,
        };
        if let Some(old) = std::mem::replace(slot, context) {
            old.gone.send_replace(true);
        }
    }
}

impl Model {
    pub(crate) fn new(target: &Arc<str>, session: Session, viewport: Size) -> Self {
        let mut model = Self {
            frames: HashMap::new(),
            by_id: HashMap::new(),
            targets: HashMap::new(),
            workers: HashSet::new(),
            dialog: None,
            barriers: HashMap::new(),
            viewport,
            zoom: 1.0,
            title_watch: None,
            closed: None,
            navigations: 0,
            requests: HashMap::new(),
            numbered: 0,
            color_scheme: None,
            intercept_files: false,
            order: VecDeque::new(),
            log: VecDeque::new(),
            next_frame: 1,
            next_seq: 1,
        };
        // The main frame's id is its target's until the frame tree names it.
        model
            .frames
            .insert(MAIN, FrameData::new(Arc::clone(target), None, 0));
        model.by_id.insert(Arc::clone(target), MAIN);
        model.targets.insert(
            Arc::clone(target),
            Target {
                session,
                swapped_in: false,
                contexts: HashMap::new(),
            },
        );
        model
    }

    /// The main frame is there from the start to the end.
    #[allow(clippy::expect_used)]
    pub(crate) fn main(&self) -> &FrameData {
        self.frames.get(&MAIN).expect("a page has a main frame")
    }

    pub(crate) fn frame_of(&self, id: &str) -> Option<FrameKey> {
        self.by_id.get(id).copied()
    }

    pub(crate) fn tree(&self) -> Vec<FrameKey> {
        let mut found = Vec::with_capacity(self.frames.len());
        let mut next = vec![MAIN];
        while let Some(key) = next.pop() {
            found.push(key);
            if let Some(frame) = self.frames.get(&key) {
                next.extend(frame.children.iter().rev());
            }
        }
        found
    }

    pub(crate) fn live_sessions(&self) -> Vec<Session> {
        self.targets
            .values()
            .map(|target| target.session.clone())
            .collect()
    }

    /// The target whose process draws the frame, by its id.
    pub(crate) fn target_of(&self, frame: FrameKey) -> Option<(&Arc<str>, &Target)> {
        let mut key = frame;
        loop {
            let frame = self.frames.get(&key)?;
            if let Some(found) = self.targets.get_key_value(&frame.id) {
                return Some(found);
            }
            key = frame.parent?;
        }
    }

    /// Whether events about the frame from `target` are of a process it has left.
    pub(crate) fn is_stale(&self, target: &str, frame: &str) -> bool {
        let Some(key) = self.frame_of(frame) else {
            return true;
        };
        self.target_of(key)
            .is_some_and(|(id, owner)| &**id != target && !owner.swapped_in)
    }

    pub(crate) fn attach_frame(&mut self, id: &Arc<str>, parent: Option<FrameKey>) {
        let Some(parent) = parent else {
            // The main frame keeps its key when its id changes with its process.
            if let Some(main) = self.frames.get_mut(&MAIN) {
                let old = std::mem::replace(&mut main.id, Arc::clone(id));
                self.by_id.remove(&old);
            }
            self.by_id.insert(Arc::clone(id), MAIN);
            return;
        };
        if self.by_id.contains_key(id) {
            return;
        }
        let key = FrameKey(self.next_frame);
        self.next_frame += 1;
        let seq = self.allocate_seq();
        self.frames
            .insert(key, FrameData::new(Arc::clone(id), Some(parent), seq));
        self.by_id.insert(Arc::clone(id), key);
        if let Some(parent) = self.frames.get_mut(&parent) {
            parent.children.push(key);
        }
    }

    fn allocate_seq(&mut self) -> u32 {
        let seq = self.next_seq;
        self.next_seq += 1;
        seq
    }

    pub(crate) fn remove_children(&mut self, key: FrameKey) -> bool {
        let children = match self.frames.get_mut(&key) {
            Some(frame) => std::mem::take(&mut frame.children),
            None => return false,
        };
        let any = !children.is_empty();
        for child in children {
            self.remove_frame(child);
        }
        any
    }

    pub(crate) fn remove_frame(&mut self, key: FrameKey) {
        self.remove_children(key);
        if key == MAIN {
            return;
        }
        let Some(mut frame) = self.frames.remove(&key) else {
            return;
        };
        frame.set_context(World::Main, None);
        frame.set_context(World::Own, None);
        self.by_id.remove(&frame.id);
        if let Some(parent) = frame.parent.and_then(|key| self.frames.get_mut(&key)) {
            parent.children.retain(|child| *child != key);
        }
    }

    /// Notes one end of a main frame navigation and lets go of the actions that waited for it.
    pub(crate) fn navigated(&mut self, navigation: Navigation) {
        self.navigations += 1;
        if self.log.len() == KEPT_NAVIGATIONS {
            self.log.pop_front();
        }
        self.log.push_back(navigation);
        for waits in self.barriers.values_mut() {
            *waits = false;
        }
    }

    pub(crate) fn navigations_since(&self, since: u64) -> impl Iterator<Item = Navigation> {
        let new = usize::try_from(self.navigations.saturating_sub(since)).unwrap_or(usize::MAX);
        self.log
            .iter()
            .skip(self.log.len().saturating_sub(new))
            .cloned()
    }

    pub(crate) fn committed(&mut self, key: FrameKey, url: String, document: Option<Arc<str>>) {
        self.remove_children(key);
        let seq = self.next_seq;
        let Some(frame) = self.frames.get_mut(&key) else {
            return;
        };
        let previous = std::mem::replace(&mut frame.url, url.clone());
        // A later navigation may already be under way.
        frame.pending = frame
            .pending
            .take()
            .filter(|pending| pending.document.is_some() && pending.document != document);
        frame.lifecycle = Lifecycle::default();
        if key == MAIN && !previous.is_empty() && previous != "about:blank" {
            frame.seq = seq;
            self.next_seq += 1;
        }
        if key == MAIN {
            self.navigated(Navigation {
                url,
                document,
                same_document: false,
                error: None,
            });
        }
    }

    pub(crate) fn moved_within(&mut self, key: FrameKey, url: &str) {
        let Some(frame) = self.frames.get_mut(&key) else {
            return;
        };
        if frame.pending == Some(Pending::default()) {
            frame.pending = None;
        }
        url.clone_into(&mut frame.url);
        if key == MAIN {
            self.navigated(Navigation {
                url: url.to_owned(),
                document: None,
                same_document: true,
                error: None,
            });
        }
    }

    /// Ends the pending navigation of a frame, if it is the one for `document`.
    pub(crate) fn aborted(&mut self, key: FrameKey, error: &str, document: Option<&Arc<str>>) {
        let Some(frame) = self.frames.get_mut(&key) else {
            return;
        };
        let Some(pending) = &frame.pending else {
            return;
        };
        if document.is_some() && pending.document.as_ref() != document {
            return;
        }
        let pending = frame.pending.take();
        let url = frame.url.clone();
        if key == MAIN {
            self.navigated(Navigation {
                url,
                document: pending.and_then(|pending| pending.document),
                same_document: false,
                error: Some(error.to_owned()),
            });
        }
    }

    pub(crate) fn add_request(&mut self, id: &Arc<str>, request: Request) {
        if self.requests.insert(Arc::clone(id), request).is_none() {
            self.order.push_back(Arc::clone(id));
        }
        while self.order.len() > KEPT_REQUESTS {
            if let Some(old) = self.order.pop_front() {
                self.requests.remove(&old);
            }
        }
    }

    pub(crate) fn end_request(&mut self, id: &str) -> Option<Request> {
        let request = self.requests.remove(id)?;
        // Mostly one of the oldest.
        if let Some(at) = self.order.iter().position(|known| &**known == id) {
            self.order.remove(at);
        }
        Some(request)
    }

    pub(crate) fn close(&mut self, why: CdpError) {
        self.closed.get_or_insert(why);
        self.dialog = None;
        for frame in self.frames.values_mut() {
            frame.set_context(World::Main, None);
            frame.set_context(World::Own, None);
        }
    }
}
