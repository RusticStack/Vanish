//! The Workflows page: a server's runs and open questions, one run as a story, and the files
//! that define the workflows.
//!
//! `vanish-client` decides what is listed and how a run reads. A server's list is subscribed to
//! once, however many views show it.

mod shown;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use nsh_core::prelude::*;
use vanish_client::contracts::{
    Empty, WorkflowAnswerInput, WorkflowDefinitionDeleteInput, WorkflowDefinitionSaveInput,
    WorkflowRun, WorkflowRunCancelInput, WorkflowRunDetail, WorkflowRunGetInput,
    WorkflowRunsSubscribeInput, WorkflowRunsUpdate, methods,
};
use vanish_client::workflows::{Board, Filter, Line, Row, Story};
use vanish_client::{Changes, FeedEvent, Phase, ServerKey};

use crate::live::{self, ListChange, Listening, LiveList, LiveValue, Rows};
use shown::{
    WorkflowCard, WorkflowEvidence, WorkflowFacts, WorkflowFileChange, WorkflowFiles,
    WorkflowFilter, WorkflowLine, WorkflowListState, WorkflowQuestion, WorkflowRow,
    WorkflowRunState,
};

/// What the nshm exports for workflows.
pub fn register(registry: &mut Registry) {
    registry
        .module::<Workflows>()
        .class::<WorkflowList>()
        .class::<WorkflowStory>();
}

/// How long a run is left alone after its steps were read.
const REST: Duration = Duration::from_millis(250);

thread_local! {
    static HUBS: RefCell<HashMap<ServerKey, Weak<Hub>>> = RefCell::new(HashMap::new());
}

/// A server's list, for everything that shows some of it.
struct Hub {
    server: ServerKey,
    board: RefCell<Board>,
    error: RefCell<Option<String>>,
    /// The subscription behind it.
    feed: Option<u64>,
    _listening: Option<Listening>,
}

impl Hub {
    fn of(server: &str) -> Rc<Self> {
        let key = ServerKey::new(server);
        HUBS.with_borrow_mut(|hubs| {
            hubs.retain(|_, hub| hub.strong_count() > 0);
            if let Some(hub) = hubs.get(&key).and_then(Weak::upgrade) {
                return hub;
            }
            let hub = Self::follow(key.clone());
            hubs.insert(key, Rc::downgrade(&hub));
            hub
        })
    }

    fn follow(server: ServerKey) -> Rc<Self> {
        Rc::new_cyclic(|hub: &Weak<Self>| {
            let hub = hub.clone();
            let input = WorkflowRunsSubscribeInput {
                changes: Some(true),
            };
            let feed = live::client()
                .map(|client| client.watch::<methods::WorkflowsSubscribe>(server.clone(), &input));
            Self {
                server,
                board: RefCell::default(),
                error: RefCell::default(),
                feed: feed.as_ref().map(|feed| feed.id),
                _listening: feed.map(|feed| {
                    let feed = RefCell::new(feed);
                    live::listen(move |_, changes| {
                        let mut feed = feed.borrow_mut();
                        if !changes.feeds.contains(&feed.id) {
                            return;
                        }
                        let Some(hub) = hub.upgrade() else { return };
                        while let Some(event) = feed.try_next() {
                            hub.hear(event);
                        }
                    })
                }),
            }
        })
    }

    fn hear(&self, event: FeedEvent<WorkflowRunsUpdate>) {
        match event {
            FeedEvent::Value(update) => {
                self.error.take();
                self.board.borrow_mut().apply(update);
            }
            // A whole list follows; until then the old one is better than none.
            FeedEvent::Restarted => {}
            FeedEvent::Failed(error) => {
                self.error.replace(Some(error.to_string()));
            }
        }
    }

    fn heard(&self, changes: &Changes) -> bool {
        self.feed.is_some_and(|feed| changes.feeds.contains(&feed))
    }

    fn facts(&self) -> WorkflowFacts {
        let server = live::client().and_then(|client| client.server(&self.server));
        let on = server
            .as_ref()
            .and_then(|server| server.config.as_ref())
            .map(|config| config.settings.workflows_enabled);
        let facts = self.board.borrow().facts();
        let state = match on {
            Some(false) => WorkflowListState::Off,
            _ if facts.loaded => WorkflowListState::Shown,
            _ => WorkflowListState::Loading,
        };
        let away = server.is_none_or(|server| server.connection.phase != Phase::Connected);
        WorkflowFacts::new(facts, state, away, self.error.borrow().clone())
    }
}

/// The runs and open questions of a server, as a filter lists them.
#[class]
pub struct WorkflowList {
    hub: Rc<Hub>,
    filter: Rc<RefCell<Filter>>,
    rows: LiveList<Row>,
    facts: LiveValue<WorkflowFacts>,
}

#[class]
impl WorkflowList {
    /// Follows the workflows of a server.
    pub fn new(server: String) -> Self {
        let hub = Hub::of(&server);
        let filter = Rc::new(RefCell::new(Filter::default()));
        let rows = {
            let (heard, hub, filter) = (hub.clone(), hub.clone(), filter.clone());
            LiveList::new(
                move |changes| heard.heard(changes),
                move |_| {
                    let rows = hub.board.borrow().rows(&filter.borrow());
                    rows.into_iter()
                        .map(|row| (row.key.clone().into(), row))
                        .collect::<Rows<_>>()
                },
            )
        };
        let facts = {
            let (heard, hub) = (hub.clone(), hub.clone());
            LiveValue::new(
                move |changes| {
                    let server = changes.servers.get(&heard.server);
                    heard.heard(changes)
                        || server.is_some_and(|changed| changed.connection || changed.config)
                },
                move |_| hub.facts(),
            )
        };
        Self {
            hub,
            filter,
            rows,
            facts,
        }
    }

    /// Lists other rows.
    pub fn show(&self, filter: WorkflowFilter) {
        self.filter.replace(filter.into());
        self.rows.refresh();
    }

    /// The key of every row, in order.
    pub fn keys(&self) -> Vec<SharedString> {
        self.rows.keys()
    }

    /// The row under a key.
    pub fn row(&self, key: String) -> Option<WorkflowRow> {
        self.rows.row(&key).map(WorkflowRow::from)
    }

    /// Hears every later change of the rows.
    pub fn on_change(&self, #[args(change)] listener: Callback<ListChange>) -> Stop {
        self.rows.on_change(listener)
    }

    /// What the page says around the rows.
    pub fn facts(&self) -> WorkflowFacts {
        self.facts.now()
    }

    /// Hears every later state of the facts.
    pub fn on_facts(&self, #[args(facts)] listener: Callback<WorkflowFacts>) -> Stop {
        self.facts.on_change(listener)
    }

    /// A question by its key: an open one, or one that was answered here.
    pub fn question(&self, key: String) -> Option<WorkflowQuestion> {
        let board = self.hub.board.borrow();
        let open = board.is_open(&key);
        Some(WorkflowQuestion::new(board.question(&key)?, open))
    }

    /// Notes that a question was answered here: its row stays, crossed out.
    pub fn answered(&self, key: String, choice: String) {
        self.hub.board.borrow_mut().answer(&key, &choice);
        self.rows.refresh();
        self.facts.refresh();
    }

    /// Lets the rows of what was answered here go.
    pub fn forget_answers(&self) {
        self.hub.board.borrow_mut().forget_answers();
        self.rows.refresh();
        self.facts.refresh();
    }
}

/// One run: what it did, does and waits for.
#[class]
pub struct WorkflowStory {
    teller: Rc<Teller>,
    _listening: Listening,
}

struct Teller {
    hub: Rc<Hub>,
    run_id: String,
    story: Rc<RefCell<Story>>,
    state: Rc<RefCell<WorkflowRunState>>,
    lines: LiveList<Line>,
    head: LiveValue<WorkflowRunState>,
    detail: RefCell<Option<Arc<WorkflowRunDetail>>>,
    /// The list's rows of the run and of what it invoked when its steps were read last.
    seen: RefCell<Vec<Arc<WorkflowRun>>>,
    reading: Cell<bool>,
    again: Cell<bool>,
}

impl Teller {
    fn new(server: &str, run_id: String) -> Rc<Self> {
        let story = Rc::new(RefCell::new(Story::default()));
        let state = Rc::new(RefCell::new(WorkflowRunState::default()));
        let (told, shown) = (story.clone(), state.clone());
        Rc::new(Self {
            hub: Hub::of(server),
            run_id,
            story,
            state,
            // Told anew by hand, once the list and the steps are both there.
            lines: LiveList::new(
                |_| false,
                move |_| {
                    let story = told.borrow();
                    let lines = story.lines().iter();
                    lines
                        .map(|line| (line.key.clone().into(), line.clone()))
                        .collect()
                },
            ),
            head: LiveValue::new(|_| false, move |_| shown.borrow().clone()),
            detail: RefCell::default(),
            seen: RefCell::default(),
            reading: Cell::new(false),
            again: Cell::new(false),
        })
    }

    /// Takes a change of the list: what it says shows now, and new steps are read.
    fn hear(self: &Rc<Self>) {
        let now: Vec<Arc<WorkflowRun>> = {
            let board = self.hub.board.borrow();
            let own = board.run(&self.run_id);
            own.into_iter()
                .chain(board.children(&self.run_id))
                .cloned()
                .collect()
        };
        let same = {
            let seen = self.seen.borrow();
            now.len() == seen.len() && now.iter().zip(&*seen).all(|(a, b)| Arc::ptr_eq(a, b))
        };
        // A run beyond the list does not say when it changed.
        if !same || now.is_empty() {
            self.seen.replace(now);
            self.read();
        }
        self.tell();
    }

    fn read(self: &Rc<Self>) {
        self.again.set(true);
        if self.reading.replace(true) {
            return;
        }
        // The run may leave the screen while its steps are on their way.
        let held = Rc::downgrade(self);
        let server = self.hub.server.clone();
        let input = WorkflowRunGetInput {
            run_id: self.run_id.clone(),
        };
        live::keep_running(async move {
            loop {
                match held.upgrade() {
                    Some(teller) if teller.again.replace(false) => {}
                    Some(teller) => return teller.reading.set(false),
                    None => return,
                }
                let answer = live::command(|client| {
                    client.call::<methods::WorkflowsGet>(server.clone(), &input)
                })
                .await;
                let Some(teller) = held.upgrade() else { return };
                teller.take(answer);
                drop(teller);
                timer(REST).await;
            }
        });
    }

    fn take(&self, answer: Result<WorkflowRunDetail, String>) {
        match answer {
            Ok(detail) => {
                self.detail.replace(Some(Arc::new(detail)));
                self.state.borrow_mut().error = None;
            }
            // What was read before stays: the server may only be away.
            Err(error) => self.state.borrow_mut().error = Some(error),
        }
        self.state.borrow_mut().reads += 1;
        self.tell();
    }

    fn tell(&self) {
        if let Some(detail) = self.detail.borrow().clone() {
            let story = Story::tell(detail, &self.hub.board.borrow());
            self.state.borrow_mut().head = Some(story.head().clone().into());
            self.story.replace(story);
        }
        self.lines.refresh();
        self.head.refresh();
    }
}

#[class]
impl WorkflowStory {
    /// Follows a run.
    pub fn new(server: String, run: String) -> Self {
        let teller = Teller::new(&server, run);
        let held = Rc::downgrade(&teller);
        let listening = live::listen(move |_, changes| {
            if let Some(teller) = held.upgrade()
                && teller.hub.heard(changes)
            {
                teller.hear();
            }
        });
        teller.hear();
        Self {
            teller,
            _listening: listening,
        }
    }

    /// What stands above the story.
    pub fn now(&self) -> WorkflowRunState {
        self.teller.head.now()
    }

    /// Hears every later state of it.
    pub fn on_state(&self, #[args(state)] listener: Callback<WorkflowRunState>) -> Stop {
        self.teller.head.on_change(listener)
    }

    /// The key of every line, in order.
    pub fn keys(&self) -> Vec<SharedString> {
        self.teller.lines.keys()
    }

    /// The line under a key.
    pub fn row(&self, key: String) -> Option<WorkflowLine> {
        self.teller.lines.row(&key).map(WorkflowLine::from)
    }

    /// Hears every later change of the lines.
    pub fn on_change(&self, #[args(change)] listener: Callback<ListChange>) -> Stop {
        self.teller.lines.on_change(listener)
    }

    /// Everything about a line, or about how the run ended (`end`).
    pub fn card(&self, key: String) -> Option<WorkflowCard> {
        self.teller
            .story
            .borrow()
            .card(&key)
            .map(WorkflowCard::from)
    }

    /// What the run did besides asking, a line for each step.
    pub fn evidence(&self) -> Vec<WorkflowEvidence> {
        let evidence = self.teller.story.borrow().evidence();
        evidence.into_iter().map(WorkflowEvidence::from).collect()
    }
}

/// What is done to runs and to the files of workflows.
#[module]
pub struct Workflows;

#[module]
impl Workflows {
    /// Answers a question of a run.
    pub async fn answer(
        server: String,
        run: String,
        name: String,
        choice: String,
        reason: Option<String>,
    ) -> Result<(), String> {
        let input = WorkflowAnswerInput {
            run_id: run,
            name,
            choice,
            reason: reason.filter(|reason| !reason.trim().is_empty()),
        };
        let at = ServerKey::new(server);
        live::command(|client| client.call::<methods::WorkflowsAnswer>(at, &input)).await?;
        Ok(())
    }

    /// Lets a paused run go on at the step that failed.
    pub async fn resume(server: String, run: String) -> Result<(), String> {
        let input = WorkflowRunGetInput { run_id: run };
        let at = ServerKey::new(server);
        live::command(|client| client.call::<methods::WorkflowsResume>(at, &input)).await?;
        Ok(())
    }

    /// Ends a run and its agents.
    pub async fn cancel(server: String, run: String) -> Result<(), String> {
        let input = WorkflowRunCancelInput {
            run_id: run,
            reason: None,
        };
        let at = ServerKey::new(server);
        live::command(|client| client.call::<methods::WorkflowsCancel>(at, &input)).await?;
        Ok(())
    }

    /// Reads the files that define a server's workflows.
    pub async fn files(server: String) -> Result<WorkflowFiles, String> {
        let at = ServerKey::new(server);
        let ask = Empty::default();
        let files =
            live::command(|client| client.call::<methods::WorkflowsGetDefinition>(at, &ask));
        Ok(files.await?.into())
    }

    /// Saves only over the source the user saw. Null creates a new file.
    pub async fn save_file(
        server: String,
        name: String,
        source: String,
        if_source: Option<String>,
    ) -> Result<WorkflowFileChange, String> {
        let at = ServerKey::new(server);
        let client = live::client().ok_or("Not connected to a server.")?;
        let config = client
            .server(&at)
            .and_then(|server| server.config.clone())
            .ok_or("Not connected to a server.")?;
        if !config.environment.capabilities.workflow_file_checks {
            return Err(
                "Update this server to save workflows without overwriting unseen changes."
                    .to_owned(),
            );
        }
        let input = WorkflowDefinitionSaveInput {
            name,
            source,
            if_source,
        };
        let saved =
            live::command(|client| client.call::<methods::WorkflowsSaveDefinition>(at, &input));
        Ok(saved.await?.into())
    }

    /// Deletes a file.
    pub async fn delete_file(server: String, name: String) -> Result<WorkflowFileChange, String> {
        let input = WorkflowDefinitionDeleteInput { name };
        let at = ServerKey::new(server);
        let deleted =
            live::command(|client| client.call::<methods::WorkflowsDeleteDefinition>(at, &input));
        Ok(deleted.await?.into())
    }
}
