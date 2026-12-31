//! A comparison: of the working tree, a branch, a commit, a turn or one step of the agent.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use nsh_core::prelude::*;
use vanish_client::ServerKey;
use vanish_client::contracts::{
    OrchestrationGetFullThreadDiffInput, OrchestrationGetTurnDiffInput,
    OrchestrationV2GetTurnItemInput, OrchestrationV2TurnItem as Item,
    OrchestrationV2TurnItemStatus as ItemStatus, ReviewBranchCommitsInput,
    ReviewDiffFileContentsInput, ReviewDiffPreviewInput,
    ReviewDiffPreviewInputSourceKind as InputKind, ReviewDiffPreviewResult,
    ReviewDiffPreviewResultCompletionMode as CompletionMode, ReviewDiffPreviewSource,
    ReviewDiffPreviewSourceKind as SourceKind, ThreadId, TurnItemId, VcsListRefsInput, methods,
};
use vanish_client::files::diff::{Diff, Group, Hit, Hits, Listed, Opened, Query};
use vanish_client::files::patch::{self, Excerpt, FileDiff, Gap, Open, Row, Side, Span, Status};
use vanish_client::files::viewer::{self, Viewer};
use vanish_client::files::wire;

use super::explorer::{PathItem, paths};
use super::touched;
use super::{shared, small};
use crate::ask::ask;
use crate::chat::change_patch;
use crate::git::{FolderStatus, Hearing};
use crate::live::Listening;
use crate::work::{Listeners, Work};

/// A comparison that comes back on screen is read again when it is older than this.
const OLD: Duration = Duration::from_secs(10);
/// Hidden lines from which on they open in steps.
const STEP: u32 = 100;
/// How the server ends the changes of a turn that are longer than it sends.
const CUT: &str = "\n\n[truncated]";

/// What is compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComparisonKind {
    /// The branch with the one it started from.
    Branch,
    WorkingTree,
    Commit,
    Turn,
    /// One edit of the agent.
    ToolCall,
}

/// What to compare.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComparisonInput {
    pub server: String,
    /// The folder of the repository.
    pub folder: String,
    pub thread: Option<String>,
    pub kind: ComparisonKind,
    /// The branch to compare with; the default one when it is missing.
    pub base: Option<String>,
    pub commit: Option<String>,
    pub turn: Option<u32>,
    pub item: Option<String>,
    /// Another repository of the turn; all of them when it is missing.
    pub repository: Option<String>,
    pub ignore_whitespace: bool,
    /// Files start open.
    pub open: bool,
    pub hide_tests: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComparisonPhase {
    Loading,
    Ready,
    Failed,
    /// The text is no diff that can be drawn: it is shown as it is.
    Raw,
}

/// A repository a turn changed files in.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct RepositoryPart {
    pub path: SharedString,
    pub name: SharedString,
    /// Its folder, from the chat's.
    pub place: SharedString,
}

/// How a comparison stands.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ComparisonState {
    pub phase: ComparisonPhase,
    /// Why it failed.
    pub message: Option<SharedString>,
    /// What is missing in it.
    pub notice: Option<SharedString>,
    pub refreshing: bool,
    /// The shown files, and their lines.
    pub files: u32,
    pub added: u32,
    pub deleted: u32,
    /// Files with tests, shown or not.
    pub tests: u32,
    pub any_open: bool,
    pub base: Option<SharedString>,
    pub head: Option<SharedString>,
    /// The subject of a commit.
    pub title: Option<SharedString>,
    pub repositories: Vec<RepositoryPart>,
    /// Another number whenever the text for the view changed.
    pub drawing: u32,
    /// Another number whenever the list of files changed.
    pub listing: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
}

impl From<Status> for FileStatus {
    fn from(status: Status) -> Self {
        match status {
            Status::Modified => Self::Modified,
            Status::Added => Self::Added,
            Status::Deleted => Self::Deleted,
            Status::Renamed => Self::Renamed,
        }
    }
}

/// The header of a file.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DiffHeader {
    pub path: SharedString,
    pub previous: Option<SharedString>,
    pub status: FileStatus,
    pub added: u32,
    pub deleted: u32,
    pub open: bool,
    /// Too large to show in full.
    pub cut: bool,
    /// More than its changes is shown.
    pub whole: bool,
    pub expandable: bool,
    /// Why its lines could not be read.
    pub failure: Option<SharedString>,
}

/// Where hidden lines can be opened from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum GapSide {
    Both,
    Up,
    Down,
}

/// A row without code: hidden lines, or a note in place of the lines.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DiffRow {
    pub file: u32,
    pub note: Option<SharedString>,
    /// The file is an image that can be looked at.
    pub image: bool,
    /// How many are hidden, when that is known.
    pub lines: Option<u32>,
    pub opens: Option<GapSide>,
    /// They open in steps.
    pub steps: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum DiffSide {
    Old,
    New,
}

impl From<DiffSide> for Side {
    fn from(side: DiffSide) -> Self {
        match side {
            DiffSide::Old => Self::Old,
            DiffSide::New => Self::New,
        }
    }
}

impl From<Side> for DiffSide {
    fn from(side: Side) -> Self {
        match side {
            Side::Old => Self::Old,
            Side::New => Self::New,
        }
    }
}

/// Lines quoted from a comparison.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Quote {
    pub path: SharedString,
    /// Their places among the shown lines of the file.
    pub first: u32,
    pub last: u32,
    /// Where in the view the last of them is; -1 while the file is closed.
    pub side: DiffSide,
    pub line: i32,
    /// `+12 to +18`.
    pub label: SharedString,
    /// `worker.ts L12 to L18`.
    pub chip: SharedString,
    pub diff: SharedString,
}

/// A place the search found.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DiffHit {
    pub index: u32,
    pub file: u32,
    pub path: SharedString,
    pub side: DiffSide,
    /// Navigation goes to this side. A context line also appears on the other one.
    pub primary: bool,
    /// The number of the line on that side, from 1.
    pub line: u32,
    pub start: u32,
    pub end: u32,
}

/// An inclusive range of visible lines, counted from zero within a file.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DiffLines {
    pub path: Option<String>,
    pub start: u32,
    pub end: u32,
}

/// What a search came to.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct Found {
    pub hits: u32,
    /// There are more than these.
    pub more: bool,
    /// What is wrong in the expression.
    pub failure: Option<SharedString>,
}

/// Which of the hidden lines to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum GapOpen {
    All,
    Up,
    Down,
}

struct Shared {
    input: ComparisonInput,
    server: ServerKey,
    diff: RefCell<Diff>,
    phase: Cell<ComparisonPhase>,
    message: RefCell<Option<String>>,
    notice: RefCell<Option<String>>,
    refreshing: Cell<bool>,
    source: RefCell<Option<ReviewDiffPreviewSource>>,
    repositories: RefCell<Vec<RepositoryPart>>,
    /// The text that could not be read as a diff.
    raw: RefCell<String>,
    drawing: Cell<u32>,
    /// The text for the view is older than what is known.
    undrawn: Cell<bool>,
    listing: Cell<u32>,
    near: Cell<usize>,
    /// The list of files is being read.
    loading: Cell<bool>,
    /// Something changed meanwhile: it is read once more afterwards.
    again: Cell<bool>,
    hits: RefCell<Hits>,
    searches: Arc<AtomicUsize>,
    on_screen: Cell<bool>,
    stale: Cell<bool>,
    read_at: Cell<Option<Instant>>,
    status: RefCell<Option<Hearing>>,
    touched: RefCell<Option<Listening>>,
    work: Rc<Work>,
    listeners: Listeners,
}

/// The files of one comparison. Their lines are read as they are needed.
#[class]
pub struct Comparison(Rc<Shared>);

impl Drop for Comparison {
    fn drop(&mut self) {
        self.0.on_screen.set(false);
        self.0.cancel_find();
        self.0.work.end();
        self.0.touched.take();
        self.0.status.take();
    }
}

#[class]
impl Comparison {
    /// Makes it; `run` starts reading.
    pub fn new(input: ComparisonInput) -> Self {
        let expandable = !matches!(input.kind, ComparisonKind::Turn | ComparisonKind::ToolCall);
        let open = input.open || input.kind == ComparisonKind::ToolCall;
        Self(Rc::new(Shared {
            server: ServerKey::new(&input.server),
            diff: RefCell::new(Diff::new(open, expandable, input.hide_tests)),
            phase: Cell::new(ComparisonPhase::Loading),
            message: RefCell::default(),
            notice: RefCell::default(),
            refreshing: Cell::new(false),
            source: RefCell::default(),
            repositories: RefCell::default(),
            raw: RefCell::default(),
            drawing: Cell::new(0),
            undrawn: Cell::new(false),
            listing: Cell::new(0),
            near: Cell::new(0),
            loading: Cell::new(false),
            again: Cell::new(false),
            hits: RefCell::default(),
            searches: Arc::default(),
            on_screen: Cell::new(false),
            stale: Cell::new(false),
            read_at: Cell::new(None),
            status: RefCell::default(),
            touched: RefCell::default(),
            work: Rc::default(),
            listeners: Listeners::default(),
            input,
        }))
    }

    /// How it stands.
    pub fn state(&self) -> ComparisonState {
        let me = &self.0;
        let diff = me.diff.borrow();
        let source = me.source.borrow();
        let source = source.as_ref();
        let (added, deleted) = diff.totals();
        ComparisonState {
            phase: me.phase.get(),
            message: me.message.borrow().as_ref().map(shared),
            notice: me.notice.borrow().as_ref().map(shared),
            refreshing: me.refreshing.get(),
            files: small(diff.len()),
            added,
            deleted,
            tests: small(diff.tests()),
            any_open: diff.any_open(),
            base: source
                .and_then(|source| source.base_ref.as_ref())
                .map(shared),
            head: source
                .and_then(|source| source.head_ref.as_ref())
                .map(shared),
            title: source
                .and_then(|source| source.commit_subject.as_ref())
                .map(shared),
            repositories: me.repositories.borrow().clone(),
            drawing: me.drawing.get(),
            listing: me.listing.get(),
        }
    }

    /// Hears that the state changed.
    pub fn on_change(&self, listener: Callback<()>) {
        self.0.listeners.add(listener);
    }

    /// Reads for as long as it is used. Call it once and do not wait for it.
    pub async fn run(this: Instance<Self>) {
        let work = this.with(|comparison| {
            comparison.0.load();
            comparison.0.listen();
            comparison.0.work.clone()
        });
        drop(this);
        work.run().await;
    }

    /// The text for the view, or the one that is no diff.
    pub fn text(&self) -> String {
        let me = &self.0;
        if me.phase.get() == ComparisonPhase::Raw {
            return me.raw.borrow().clone();
        }
        me.undrawn.set(false);
        me.diff.borrow_mut().draw().to_owned()
    }

    /// The shown files as a tree. Ids of folders end with `/`.
    pub fn tree(&self) -> Vec<PathItem> {
        paths(self.0.diff.borrow().paths())
    }

    /// The header of a shown file.
    pub fn header(&self, index: u32) -> Option<DiffHeader> {
        let header = self.0.diff.borrow().header(index as usize)?;
        Some(DiffHeader {
            path: shared(&header.path),
            previous: header.previous.map(shared),
            status: header.status.into(),
            added: header.added,
            deleted: header.deleted,
            open: header.open,
            cut: header.cut,
            whole: header.whole,
            expandable: header.expandable,
            failure: header.failure.map(shared),
        })
    }

    /// Which of the shown files has a path.
    pub fn index_of(&self, path: String) -> Option<u32> {
        self.0.diff.borrow().index_of(&path).map(small)
    }

    /// What a row without code says, as the view counts them.
    pub fn row(&self, index: u32) -> Option<DiffRow> {
        let diff = self.0.diff.borrow();
        Some(match diff.row(index as usize)? {
            Row::Note { file, text } => DiffRow {
                file: small(*file),
                note: Some(shared(text)),
                image: self.0.is_image(&diff, *file),
                lines: None,
                opens: None,
                steps: false,
            },
            Row::Gap { file, gap } => DiffRow {
                file: small(*file),
                note: None,
                image: false,
                lines: gap.lines,
                opens: opens(&diff, *file, *gap),
                steps: gap.lines.is_none_or(|lines| lines > STEP),
            },
        })
    }

    /// Opens or closes a file.
    pub fn set_open(&self, index: u32, open: bool) {
        self.0.diff.borrow_mut().set_open(index as usize, open);
        self.0.redraw();
    }

    /// Opens or closes every shown file.
    pub fn set_all_open(&self, open: bool) {
        self.0.diff.borrow_mut().set_all_open(open);
        self.0.redraw();
    }

    /// Leaves files with tests out, or shows them again.
    pub fn set_hide_tests(&self, hide: bool) {
        self.0.diff.borrow_mut().set_hide_tests(hide);
        self.0.relist();
    }

    /// Says whether it is on screen: only then it follows what happens in the folder.
    pub fn watch(&self, on: bool) {
        let visible = self.0.on_screen.replace(on);
        if !on {
            self.0.cancel_find();
            self.0.status.take();
            return;
        }
        if !visible {
            self.0.follow_status();
        }
        let old = self.0.read_at.get().is_some_and(|at| at.elapsed() >= OLD);
        if self.0.stale.take() || (old && self.0.moves() && !self.0.loading.get()) {
            self.0.load();
        } else if !visible {
            self.0.read_lines();
        }
    }

    /// The first file on screen: files near it are read first.
    pub fn set_near(&self, index: u32) {
        self.0.near.set(index as usize);
    }

    /// Opens the file with a path, also one that is hidden, and gives its place.
    pub fn reveal(&self, path: String) -> Option<u32> {
        let index = self.0.diff.borrow_mut().reveal(&path);
        if let Some(index) = index {
            self.0.near.set(index);
        }
        self.0.relist();
        index.map(small)
    }

    /// Reads a file again after it failed.
    pub fn retry(&self, index: u32) {
        self.0.diff.borrow_mut().retry(index as usize);
        self.0.near.set(index as usize);
        self.0.redraw();
    }

    /// Reads the list and every file again.
    pub fn refresh(&self) {
        self.0.diff.borrow_mut().refresh();
        self.0.load();
    }

    /// Opens the hidden lines of a row.
    pub async fn open_gap(this: Instance<Self>, row: u32, open: GapOpen) -> Result<(), String> {
        let me = this.with(|comparison| comparison.0.clone());
        let Some((path, before)) = me.diff.borrow().gap(row as usize) else {
            return Ok(());
        };
        let open = match open {
            GapOpen::All => Open::All,
            GapOpen::Up => Open::Up,
            GapOpen::Down => Open::Down,
        };
        me.with_whole(|diff| diff.open_gap(&path, before, open))
            .await
    }

    /// Shows the whole file, or only its changes again.
    pub async fn show_whole(this: Instance<Self>, index: u32, whole: bool) -> Result<(), String> {
        let me = this.with(|comparison| comparison.0.clone());
        let Some(header) = me.diff.borrow().header(index as usize) else {
            return Ok(());
        };
        me.with_whole(|diff| {
            let Some(index) = diff.index_of(&header.path) else {
                return Opened::Nothing;
            };
            diff.set_open(index, true);
            diff.show_whole(index, whole)
        })
        .await
    }

    /// Quotes lines of the view, counted from 0 on one side. Null when they are of two files.
    pub fn quote(&self, side: DiffSide, start: u32, end: u32) -> Option<Quote> {
        let diff = self.0.diff.borrow();
        let (file, start) = diff.place(side.into(), start as usize)?;
        let (other, end) = diff.place(side.into(), end as usize)?;
        if file != other {
            return None;
        }
        let excerpt = diff.lines(file)?.excerpt(Span { start, end })?;
        Some(quoted(&diff, file, excerpt))
    }

    /// Follows quoted lines to where they are now.
    pub fn relocate(&self, path: String, quote: String, first: u32, last: u32) -> Option<Quote> {
        let diff = self.0.diff.borrow();
        let (file, excerpt) = diff.relocate(&path, &quote, first as usize, last as usize)?;
        Some(quoted(&diff, file, excerpt))
    }

    /// Looks for a text in every file that was read.
    pub async fn find(
        this: Instance<Self>,
        text: String,
        match_case: bool,
        word: bool,
        regex: bool,
    ) -> Found {
        let me = this.with(|comparison| comparison.0.clone());
        let searches = me.searches.clone();
        let search = searches.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        drop(this);
        let query = Query {
            text,
            case: match_case,
            word,
            regex,
        };
        let files = me.diff.borrow().searchable();
        let found =
            blocking(move || files.find(&query, || searches.load(Ordering::Relaxed) != search))
                .await;
        if me.searches.load(Ordering::Relaxed) != search {
            return Found::default();
        }
        me.hits.take();
        match found {
            Ok(Ok(hits)) => {
                let count = small(hits.all().len());
                let more = hits.more;
                me.hits.replace(hits);
                Found {
                    hits: count,
                    more,
                    failure: None,
                }
            }
            Ok(Err(why)) => Found {
                failure: Some(shared(why)),
                ..Found::default()
            },
            Err(_) => Found::default(),
        }
    }

    /// Stops the worker and releases the previous matches when Find is closed or cleared.
    pub fn cancel_find(&self) {
        self.0.cancel_find();
    }

    /// One place that was found.
    pub fn hit(&self, index: u32) -> Option<DiffHit> {
        let hits = self.0.hits.borrow();
        let hit = hits.all().get(index as usize)?;
        let path = shared(self.0.diff.borrow().path(hit.file)?);
        Some(found(
            index as usize,
            hit,
            &path,
            hit.place.side,
            hit.place.line,
        ))
    }

    /// All matches visible on either side, in navigation order.
    pub fn hits_in(&self, old: Vec<DiffLines>, fresh: Vec<DiffLines>) -> Vec<DiffHit> {
        let hits = self.0.hits.borrow();
        let mut before = on_side(&hits, Side::Old, &old).peekable();
        let mut visible = Vec::new();
        for hit in on_side(&hits, Side::New, &fresh) {
            while let Some(earlier) = before.next_if(|item| item.index <= hit.index) {
                visible.push(earlier);
            }
            visible.push(hit);
        }
        visible.extend(before);
        visible
    }

    /// The file when a line of it, counted from 0 on one side, is among those shown or below them.
    pub fn passed(&self, path: String, side: DiffSide, line: u32) -> Option<u32> {
        self.0
            .diff
            .borrow()
            .passed(&path, side.into(), line)
            .map(small)
    }
}

fn on_side<'a>(
    hits: &'a Hits,
    side: Side,
    runs: &'a [DiffLines],
) -> impl Iterator<Item = DiffHit> + 'a {
    let ranges = runs.iter().filter_map(|run| {
        let path = run.path.as_deref().filter(|path| !path.is_empty())?;
        Some((path, run.start, run.end))
    });
    hits.visible(side, ranges)
        .into_iter()
        .flat_map(move |(path, line, indices)| {
            let path = shared(path);
            indices.map(move |at| found(at, &hits.all()[at], &path, side, line))
        })
}

fn found(index: usize, hit: &Hit, path: &SharedString, side: Side, line: u32) -> DiffHit {
    DiffHit {
        index: small(index),
        file: small(hit.file),
        path: path.clone(),
        side: side.into(),
        primary: side == hit.place.side,
        line,
        start: small(hit.start),
        end: small(hit.end),
    }
}

fn opens(diff: &Diff, file: usize, gap: Gap) -> Option<GapSide> {
    if gap.lines == Some(0) || !diff.header(file)?.expandable {
        return None;
    }
    let lines = diff.lines(file)?.lines().len();
    Some(match gap.before {
        0 => GapSide::Up,
        before if before >= lines => GapSide::Down,
        _ => GapSide::Both,
    })
}

fn quoted(diff: &Diff, file: usize, excerpt: Excerpt) -> Quote {
    let path = diff
        .lines(file)
        .map(|diff| diff.path.clone())
        .unwrap_or_default();
    let line = diff.view_line(file, excerpt.span.end);
    Quote {
        first: small(excerpt.first),
        last: small(excerpt.last),
        side: excerpt.span.end.side.into(),
        line: line.and_then(|line| i32::try_from(line).ok()).unwrap_or(-1),
        chip: shared(excerpt.chip(&path)),
        label: shared(&excerpt.label),
        diff: shared(&excerpt.diff),
        path: shared(path),
    }
}

impl Shared {
    fn cancel_find(&self) {
        self.searches.fetch_add(1, Ordering::Relaxed);
        self.hits.take();
    }

    /// Whether the folder has the image that a file without lines is.
    fn is_image(&self, diff: &Diff, file: usize) -> bool {
        self.moves()
            && diff.header(file).is_some_and(|header| {
                header.status != Status::Deleted && viewer::of(&header.path) == Viewer::Image
            })
    }

    /// Whether it can change by itself. A commit and an ended step cannot.
    fn moves(&self) -> bool {
        matches!(
            self.input.kind,
            ComparisonKind::Branch | ComparisonKind::WorkingTree
        )
    }

    fn listen(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        let heard = touched::listen(self.server.clone(), self.input.folder.clone(), move |_| {
            if let Some(me) = me.upgrade() {
                me.outdated();
            }
        });
        self.touched.replace(Some(heard));
    }

    fn follow_status(self: &Rc<Self>) {
        if !self.moves() {
            return;
        }
        let status = FolderStatus::of(&self.server, &self.input.folder);
        let me = Rc::downgrade(self);
        let known = RefCell::new(status.whole());
        let source = Rc::downgrade(&status);
        let hearing = status.listen(move || {
            let (Some(me), Some(status)) = (me.upgrade(), source.upgrade()) else {
                return;
            };
            let Some(now) = status.whole() else {
                return;
            };
            // The first answer tells how it is, not that something changed.
            let before = known.replace(Some(now.clone()));
            if before.is_some_and(|before| before != now) {
                me.outdated();
            }
        });
        self.status.replace(Some(hearing));
    }

    fn outdated(self: &Rc<Self>) {
        let failed = self.phase.get() == ComparisonPhase::Failed;
        if !self.moves() && !failed {
            return;
        }
        if self.on_screen.get() {
            self.load();
        } else {
            self.stale.set(true);
        }
    }

    fn post(&self) {
        self.listeners.post();
    }

    /// What is open, or the lines of a file, changed.
    fn redraw(self: &Rc<Self>) {
        self.read_lines();
        self.undrawn.set(true);
        self.drawing.set(self.drawing.get() + 1);
        self.post();
    }

    /// The files changed.
    fn relist(self: &Rc<Self>) {
        self.cancel_find();
        self.listing.set(self.listing.get() + 1);
        self.redraw();
    }

    fn load(self: &Rc<Self>) {
        if !self.on_screen.get() {
            self.stale.set(true);
            return;
        }
        if self.loading.replace(true) {
            self.again.set(true);
            return;
        }
        if matches!(
            self.phase.get(),
            ComparisonPhase::Ready | ComparisonPhase::Raw
        ) {
            self.refreshing.set(true);
        } else {
            self.phase.set(ComparisonPhase::Loading);
        }
        self.post();
        let me = self.clone();
        self.work.start(async move {
            if !me.on_screen.get() {
                me.loading.set(false);
                me.refreshing.set(false);
                me.again.set(false);
                me.stale.set(true);
                return;
            }
            let read = match me.input.kind {
                ComparisonKind::Turn => me.read_turn().await,
                ComparisonKind::ToolCall => me.read_step().await,
                _ => me.read_git().await,
            };
            me.loading.set(false);
            me.refreshing.set(false);
            me.read_at.set(Some(Instant::now()));
            // A comparison that could not be read again stays as it was.
            if let Err(why) = read {
                if me.phase.get() == ComparisonPhase::Loading {
                    me.message.replace(Some(why));
                    me.phase.set(ComparisonPhase::Failed);
                } else {
                    me.read_lines();
                }
            }
            me.post();
            if me.again.take() {
                me.load();
            }
        });
    }

    fn ready(self: &Rc<Self>) {
        self.phase.set(ComparisonPhase::Ready);
        self.message.take();
        self.relist();
    }

    fn preview(&self) -> ReviewDiffPreviewInput {
        let input = &self.input;
        let source_kind = match input.kind {
            ComparisonKind::Branch => Some(InputKind::BranchRange),
            ComparisonKind::WorkingTree => Some(InputKind::WorkingTree),
            _ => None,
        };
        ReviewDiffPreviewInput {
            cwd: input.folder.clone(),
            base_ref: input
                .base
                .clone()
                .filter(|_| input.kind == ComparisonKind::Branch),
            merge_base: None,
            commit_sha: input
                .commit
                .clone()
                .filter(|_| input.kind == ComparisonKind::Commit),
            ignore_whitespace: Some(input.ignore_whitespace),
            source_kind,
            tracked_only: None,
            completion_token: None,
            completion_delta: None,
            include_file_fingerprints: None,
            metadata_only: None,
            file: None,
            files: None,
        }
    }

    async fn ask_preview(
        &self,
        input: &ReviewDiffPreviewInput,
    ) -> Result<ReviewDiffPreviewResult, String> {
        ask::<methods::ReviewGetDiffPreview>(&self.server, input).await
    }

    /// The list of changed files, tracked ones first. Their lines follow as they are needed.
    async fn read_git(self: &Rc<Self>) -> Result<(), String> {
        let mut input = self.preview();
        input.metadata_only = Some(true);
        input.include_file_fingerprints = Some(true);
        input.tracked_only = self.moves().then_some(true);
        let first = self.ask_preview(&input).await?;
        let token = first
            .completion_token
            .clone()
            .filter(|_| first.incomplete == Some(true));
        let (source, tracked) = files_of(first);
        self.source.replace(source);
        let known = self.phase.get() == ComparisonPhase::Ready;
        let Some(token) = token else {
            self.notice.take();
            self.diff.borrow_mut().list(tracked);
            self.ready();
            return Ok(());
        };
        // On a refresh the untracked files stay until all is known.
        if !known {
            self.diff.borrow_mut().list(tracked.clone());
            self.ready();
        }
        if !self.on_screen.get() {
            self.stale.set(true);
            return Ok(());
        }
        input.tracked_only = None;
        input.completion_token = Some(token);
        input.completion_delta = Some(true);
        let second = self.ask_preview(&input).await;
        let notice = second.is_err().then_some(
            "Showing tracked changes. Untracked changes could not be loaded. Refresh to retry.",
        );
        self.notice.replace(notice.map(str::to_owned));
        let files = match second {
            Err(_) => tracked,
            Ok(second) => match second.completion_mode {
                Some(CompletionMode::Unchanged) => tracked,
                Some(CompletionMode::AppendFiles) => {
                    let mut files = tracked;
                    files.extend(files_of(second).1);
                    files
                }
                None => {
                    let (source, files) = files_of(second);
                    self.source.replace(source);
                    files
                }
            },
        };
        self.diff.borrow_mut().list(files);
        self.ready();
        Ok(())
    }

    /// Asks for the lines that are needed next.
    fn read_lines(self: &Rc<Self>) {
        if !self.on_screen.get()
            || matches!(
                self.input.kind,
                ComparisonKind::Turn | ComparisonKind::ToolCall
            )
        {
            return;
        }
        let groups = self.diff.borrow_mut().reads(self.near.get());
        for group in groups {
            let me = self.clone();
            self.work.start(async move {
                if !me.on_screen.get() {
                    me.diff.borrow_mut().cancel(&group);
                    return;
                }
                let answers = me.read_group(&group).await;
                let changed = match answers {
                    Ok(answers) => me.diff.borrow_mut().answered(&group, answers),
                    Err(why) => me.diff.borrow_mut().failed(&group, &why),
                };
                if changed {
                    me.redraw();
                } else {
                    me.read_lines();
                }
            });
        }
    }

    async fn read_group(
        &self,
        group: &Group,
    ) -> Result<Vec<vanish_client::files::diff::Answer>, String> {
        let mut input = self.preview();
        input.merge_base = self
            .source
            .borrow()
            .as_ref()
            .and_then(|source| source.merge_base.clone());
        input.files = Some(
            group
                .files()
                .iter()
                .map(|file| wire::wanted(file, self.source_kind()))
                .collect(),
        );
        let sources = self.ask_preview(&input).await?.sources;
        let answers = blocking(move || wire::answers(&sources));
        answers.await.map_err(|error| error.to_string())?
    }

    fn source_kind(&self) -> SourceKind {
        match self.input.kind {
            ComparisonKind::Branch => SourceKind::BranchRange,
            ComparisonKind::Commit => SourceKind::Commit,
            _ => SourceKind::WorkingTree,
        }
    }

    /// Does something that may need the text of the whole file, which is read then.
    async fn with_whole(self: &Rc<Self>, act: impl Fn(&mut Diff) -> Opened) -> Result<(), String> {
        let opened = act(&mut self.diff.borrow_mut());
        if let Opened::Needs(file) = opened {
            let text = self.contents(&file).await?;
            self.diff.borrow_mut().complete(&file.path, &text)?;
            act(&mut self.diff.borrow_mut());
        }
        self.redraw();
        Ok(())
    }

    async fn contents(&self, file: &Listed) -> Result<String, String> {
        let (base_ref, head_ref) = {
            let source = self.source.borrow();
            let source = source
                .as_ref()
                .ok_or("Diff file contents are unavailable for this selection.")?;
            (source.base_ref.clone(), source.head_ref.clone())
        };
        let input = ReviewDiffFileContentsInput {
            cwd: self.input.folder.clone(),
            source_kind: self.source_kind(),
            change_type: wire::change_type(file),
            base_ref,
            head_ref,
            old_path: file.previous.clone().unwrap_or_else(|| file.path.clone()),
            new_path: file.path.clone(),
        };
        let answer = ask::<methods::ReviewGetDiffFileContents>(&self.server, &input).await?;
        Ok(answer.new_contents)
    }

    async fn read_turn(self: &Rc<Self>) -> Result<(), String> {
        let thread = self.input.thread.as_deref().unwrap_or_default();
        let thread_id = ThreadId::new(thread).map_err(|error| error.to_string())?;
        let turn = u64::from(self.input.turn.unwrap_or(1).max(1));
        let ignore_whitespace = Some(self.input.ignore_whitespace);
        let answer = if turn == 1 {
            let input = OrchestrationGetFullThreadDiffInput {
                thread_id,
                to_turn_count: turn,
                ignore_whitespace,
            };
            ask::<methods::GetFullThreadDiff>(&self.server, &input).await?
        } else {
            let input = OrchestrationGetTurnDiffInput {
                from_turn_count: turn - 1,
                to_turn_count: turn,
                thread_id,
                ignore_whitespace,
            };
            ask::<methods::GetTurnDiff>(&self.server, &input).await?
        };
        let others = answer.repositories.unwrap_or_default();
        let part = |part: &vanish_client::contracts::ThreadTurnRepositoryDiff| RepositoryPart {
            path: shared(&part.repository_path),
            name: shared(&part.name),
            place: shared(&part.relative_path),
        };
        self.repositories.replace(others.iter().map(part).collect());
        // One that this turn did not change is not asked for: all are shown then.
        let chosen = self.input.repository.as_deref();
        let chosen =
            chosen.filter(|chosen| others.iter().any(|other| other.repository_path == *chosen));
        let mut texts = Vec::new();
        if chosen.is_none() {
            texts.push((String::new(), answer.diff));
        }
        for other in others {
            match chosen {
                None => texts.push((other.relative_path, other.diff)),
                Some(chosen) if chosen == other.repository_path => {
                    texts.push((String::new(), other.diff))
                }
                Some(_) => {}
            }
        }
        self.show_text(texts, 0).await
    }

    async fn read_step(self: &Rc<Self>) -> Result<(), String> {
        let invalid = |error: &dyn std::fmt::Display| error.to_string();
        let input = OrchestrationV2GetTurnItemInput {
            thread_id: ThreadId::new(self.input.thread.as_deref().unwrap_or_default())
                .map_err(|error| invalid(&error))?,
            item_id: TurnItemId::new(self.input.item.as_deref().unwrap_or_default())
                .map_err(|error| invalid(&error))?,
            revision: None,
        };
        let answer = ask::<methods::GetTurnItem>(&self.server, &input).await?;
        let Some(Item::FileChange(change)) = answer.item else {
            return Err("This tool call is no longer available.".to_owned());
        };
        let failed = matches!(change.status, ItemStatus::Failed);
        let patch = change_patch(&change, failed).unwrap_or_default();
        let named = change.changes.as_ref().map_or(0, Vec::len);
        self.show_text(vec![(String::new(), patch)], named).await
    }

    /// Shows changes that came in one piece, each text with the folder its files lie in.
    /// `named` files were said to be changed.
    async fn show_text(
        self: &Rc<Self>,
        texts: Vec<(String, String)>,
        named: usize,
    ) -> Result<(), String> {
        let cut = texts.iter().any(|(_, text)| text.trim_end().ends_with(CUT));
        let read = blocking(move || {
            let mut files: Vec<FileDiff> = Vec::new();
            for (folder, text) in &texts {
                let text = text.trim_end().strip_suffix(CUT).unwrap_or(text);
                if text.trim().is_empty() {
                    continue;
                }
                let Ok(read) = patch::read(text) else {
                    let whole: Vec<&str> = texts.iter().map(|(_, text)| text.as_str()).collect();
                    return Err(whole.join("\n"));
                };
                files.extend(read.into_iter().map(|file| within(folder, file)));
            }
            Ok(files)
        });
        let read = read.await.map_err(|error| error.to_string())?;
        let mut notice = cut.then(|| "This diff is too long to show in full.".to_owned());
        match read {
            Ok(files) => {
                let left_out = named.saturating_sub(files.len());
                if left_out > 0 {
                    notice = Some(format!(
                        "This tool call changed {named} files. The recorded patch omits {left_out} of them."
                    ));
                }
                self.notice.replace(notice);
                self.diff.borrow_mut().whole(files);
                self.ready();
            }
            Err(text) => {
                self.notice.replace(notice);
                self.raw.replace(text);
                self.message
                    .replace(Some("This diff could not be read.".to_owned()));
                self.phase.set(ComparisonPhase::Raw);
                self.drawing.set(self.drawing.get() + 1);
            }
        }
        Ok(())
    }
}

/// A file of another repository, named from the folder of the chat.
fn within(folder: &str, mut file: FileDiff) -> FileDiff {
    if !folder.is_empty() {
        file.path = format!("{folder}/{}", file.path);
        file.previous = file.previous.map(|path| format!("{folder}/{path}"));
    }
    file
}

fn files_of(answer: ReviewDiffPreviewResult) -> (Option<ReviewDiffPreviewSource>, Vec<Listed>) {
    let Some(mut source) = answer.sources.into_iter().next() else {
        return (None, Vec::new());
    };
    let files = source.files.take().unwrap_or_default();
    (Some(source), files.into_iter().map(wire::listed).collect())
}

/// A commit of a branch.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Commit {
    pub sha: SharedString,
    pub subject: SharedString,
    /// Epoch milliseconds.
    pub at: f64,
}

/// The newest commits of a branch.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct CommitList {
    pub commits: Vec<Commit>,
    pub more: bool,
}

/// A branch to compare with.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct RefRow {
    pub name: SharedString,
    /// The branch of the same name on a remote.
    pub remote: Option<SharedString>,
    /// There is no local one.
    pub remote_only: bool,
}

/// What a repository can be compared with.
#[module]
pub struct Diffs;

#[module]
impl Diffs {
    /// The commits of the branch that its base does not have.
    pub async fn commits(
        server: String,
        folder: String,
        base: Option<String>,
    ) -> Result<CommitList, String> {
        let input = ReviewBranchCommitsInput {
            cwd: folder,
            base_ref: base,
        };
        let answer =
            ask::<methods::ReviewGetBranchCommits>(&ServerKey::new(server), &input).await?;
        let commit =
            |commit: vanish_client::contracts::ReviewBranchCommitsResultCommitsItem| Commit {
                sha: shared(&commit.sha),
                subject: shared(&commit.subject),
                at: millis(&commit.committed_at),
            };
        Ok(CommitList {
            commits: answer.commits.into_iter().map(commit).collect(),
            more: answer.truncated,
        })
    }

    /// Branches whose name has a text in it. The current one is left out.
    pub async fn refs(
        server: String,
        folder: String,
        query: String,
    ) -> Result<Vec<RefRow>, String> {
        let query = query.trim();
        let input = VcsListRefsInput {
            cwd: folder,
            query: (!query.is_empty()).then(|| query.to_owned()),
            cursor: None,
            include_matching_remote_refs: Some(true),
            ref_kind: None,
            refresh: None,
            limit: Some(100),
        };
        let answer = ask::<methods::VcsListRefs>(&ServerKey::new(server), &input).await?;
        let (remote, local): (Vec<_>, Vec<_>) = answer
            .refs
            .into_iter()
            .partition(|branch| branch.is_remote == Some(true));
        // `origin/feature/x` is `feature/x` there.
        let short = |branch: &vanish_client::contracts::VcsRef| {
            let remote = branch.remote_name.clone();
            let remote = remote.or_else(|| {
                branch
                    .name
                    .split_once('/')
                    .map(|(remote, _)| remote.to_owned())
            });
            let prefix = format!("{}/", remote.unwrap_or_default());
            branch
                .name
                .strip_prefix(&prefix)
                .unwrap_or(&branch.name)
                .to_owned()
        };
        let named: Vec<(String, String)> = remote
            .iter()
            .map(|branch| (short(branch), branch.name.clone()))
            .collect();
        let of = |name: &str| {
            let same = || named.iter().filter(|(short, _)| short == name);
            same()
                .find(|(_, whole)| whole.starts_with("origin/"))
                .or_else(|| same().next())
        };
        let mut rows: Vec<RefRow> = local
            .iter()
            .filter(|branch| !branch.current)
            .map(|branch| RefRow {
                name: shared(&branch.name),
                remote: of(&branch.name).map(|(_, whole)| shared(whole)),
                remote_only: false,
            })
            .collect();
        let known = |name: &str| local.iter().any(|branch| branch.name == name);
        rows.extend(
            named
                .iter()
                .filter(|(short, _)| !known(short))
                .map(|(_, whole)| RefRow {
                    name: shared(whole),
                    remote: None,
                    remote_only: true,
                }),
        );
        Ok(rows)
    }
}

fn millis(time: &str) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "exact for the next 285,000 years"
    )]
    time.parse::<jiff::Timestamp>()
        .map_or(0.0, |time| time.as_millisecond() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comparison(kind: ComparisonKind) -> Comparison {
        Comparison::new(ComparisonInput {
            server: "local".to_owned(),
            folder: String::new(),
            thread: None,
            kind,
            base: None,
            commit: None,
            turn: None,
            item: None,
            repository: None,
            ignore_whitespace: false,
            open: false,
            hide_tests: false,
        })
    }

    #[tokio::test]
    async fn a_hidden_refresh_waits_even_when_the_queued_work_runs_later() {
        let comparison = comparison(ComparisonKind::Commit);
        let me = &comparison.0;
        comparison.refresh();
        assert!(me.stale.get() && !me.loading.get());
        comparison.watch(true);
        assert!(me.loading.get());
        comparison.watch(false);
        me.work.end();
        me.work.run().await;
        assert!(me.stale.get() && !me.loading.get());
    }

    #[tokio::test]
    async fn a_hidden_comparison_starts_no_reads_and_reopens_near_the_view() {
        let comparison = comparison(ComparisonKind::Commit);
        let me = &comparison.0;
        me.diff.borrow_mut().list(
            (0..10)
                .map(|n| Listed {
                    path: format!("f{n}"),
                    added: 3_000,
                    ..Listed::default()
                })
                .collect(),
        );
        comparison.set_all_open(true);
        let held = me.diff.borrow_mut().reads(0);
        assert_eq!(held.len(), 4);
        comparison.set_near(7);
        comparison.watch(true);
        comparison.watch(false);
        me.diff.borrow_mut().failed(&held[0], "gone");
        me.redraw();
        let available = me.diff.borrow_mut().reads(7);
        assert_eq!(available.len(), 1);
        assert_eq!(available[0].files()[0].path, "f7");
        me.diff.borrow_mut().cancel(&available[0]);
        comparison.watch(true);
        assert!(me.diff.borrow_mut().reads(0).is_empty());
        comparison.watch(false);
        me.work.end();
        me.work.run().await;
        let resumed = me.diff.borrow_mut().reads(7);
        assert_eq!(resumed.len(), 1);
        assert_eq!(resumed[0].files()[0].path, "f7");
    }

    #[test]
    fn a_context_match_is_drawn_twice_but_selected_on_its_navigation_side_only() {
        let comparison = comparison(ComparisonKind::WorkingTree);
        let files = patch::read("diff --git a/a b/a\n@@ -3,2 +6,2 @@\n-x\n+x\n 🙂x\n").unwrap();
        comparison.0.diff.borrow_mut().whole(files);
        let query = Query {
            text: "x".to_owned(),
            ..Query::default()
        };
        let hits = comparison
            .0
            .diff
            .borrow()
            .searchable()
            .find(&query, || false)
            .unwrap();
        comparison.0.hits.replace(hits);
        let ranges = || {
            vec![
                DiffLines {
                    path: Some("a".to_owned()),
                    start: 2,
                    end: 6,
                },
                DiffLines {
                    path: Some("a".to_owned()),
                    start: 3,
                    end: 6,
                },
                DiffLines {
                    path: None,
                    start: 0,
                    end: 0,
                },
            ]
        };
        let marks = comparison.hits_in(ranges(), ranges());
        assert_eq!(
            marks
                .iter()
                .map(|hit| (hit.index, hit.side, hit.line, hit.start, hit.primary))
                .collect::<Vec<_>>(),
            [
                (0, DiffSide::Old, 3, 0, true),
                (1, DiffSide::New, 6, 0, true),
                (2, DiffSide::Old, 4, 2, false),
                (2, DiffSide::New, 7, 2, true),
            ]
        );
        for at in [0, 1, 2, 0, 2, 1, 0] {
            let selected = comparison.hit(at).unwrap();
            assert_eq!(
                marks.iter().find(|mark| mark.primary && mark.index == at),
                Some(&selected)
            );
        }
        comparison.cancel_find();
        assert!(comparison.hit(0).is_none());
        assert!(comparison.hits_in(ranges(), ranges()).is_empty());
    }
}
