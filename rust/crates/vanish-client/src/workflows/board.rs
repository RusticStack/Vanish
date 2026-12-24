//! The list of a server's runs and open questions, and what of it a screen asks for.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::IndexMap;
use vanish_contracts::{
    WorkflowQuestion, WorkflowRun, WorkflowRunStatus as Status, WorkflowRunSubject,
    WorkflowRunsChange, WorkflowRunsUpdate, WorkflowSummary,
};

use super::words::{Question, Tone, millis, question, question_key, state};

/// Whose rows are listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    /// What waits for a person: open questions, and paused runs that do not go on by themselves.
    #[default]
    NeedsYou,
    /// Every piece of work; a run that another one started is part of that one.
    All,
}

/// The kinds that no workflow declares: questions asked without one, and paused runs.
pub const OTHER_KIND: &str = "";
pub const PAUSED_KIND: &str = "@paused";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub scope: Scope,
    /// Words that all have to be in the title, the workflow or a tag.
    pub text: String,
    /// Of what needs you: one kind of question.
    pub kind: Option<String>,
    /// Of what needs you: the newest first instead of the oldest.
    pub newest_first: bool,
    /// Of all runs: one workflow, also where another one invoked it.
    pub workflow: Option<String>,
    /// Of all runs: also those a workflow skipped as not its to do.
    pub skipped: bool,
}

/// What a run is about, for its mark in the list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Item {
    #[default]
    Work,
    Issue,
    PullRequest,
}

/// One line of the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// `run:<id>`, or the key of the question it is.
    pub key: String,
    pub run_id: String,
    pub title: String,
    pub item: Item,
    /// What it does right now, the state it is in, or the kind of its question.
    pub phase: String,
    pub tone: Tone,
    /// Since when, in epoch milliseconds.
    pub since: i64,
    /// While it works: when it last gave a sign of life.
    pub alive_at: Option<i64>,
    /// How many of its steps are done.
    pub done: u32,
    pub ended: bool,
    /// The open question to answer on it.
    pub question: Option<String>,
    /// What was answered here a moment ago; such a row keeps its place.
    pub answered: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kind {
    pub kind: String,
    pub label: String,
    pub count: u32,
}

/// What the page says around the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// The server has sent its list.
    pub loaded: bool,
    /// It has neither runs nor workflows.
    pub empty: bool,
    /// A file is not what runs.
    pub problem: bool,
    /// Another one whenever the files were loaded or found wrong.
    pub revision: u32,
    /// What waits for a person, also beyond the list.
    pub waiting: u32,
    pub skipped: u32,
    /// How many questions were answered here.
    pub answered: u32,
    /// The kinds of what waits.
    pub kinds: Vec<Kind>,
    /// The workflows that have run, those with something going on first.
    pub workflows: Vec<String>,
}

struct Answered {
    entry: Entry,
    question: Question,
}

/// A row with what the list is filtered and ordered by.
#[derive(Clone)]
struct Entry {
    row: Row,
    kind: String,
    at: i64,
    words: String,
}

/// A server's list.
#[derive(Default)]
pub struct Board {
    loaded: bool,
    workflows: Vec<WorkflowSummary>,
    /// Newest first.
    runs: IndexMap<String, Arc<WorkflowRun>>,
    /// By key, oldest first.
    questions: IndexMap<String, Arc<WorkflowQuestion>>,
    problem: bool,
    revision: u32,
    unlisted: u32,
    answered: IndexMap<String, Answered>,
}

/// Which run invoked which, and what waits below each.
struct Tree<'a> {
    /// The questions of each run, oldest first.
    asks: HashMap<&'a str, Vec<&'a str>>,
    children: HashMap<&'a str, Vec<&'a WorkflowRun>>,
    /// Runs that no listed run invoked, newest first.
    roots: Vec<&'a WorkflowRun>,
}

impl<'a> Tree<'a> {
    fn waits(&self, run: &WorkflowRun) -> bool {
        self.asks.contains_key(run.run_id.as_str())
    }

    fn below(&self, run: &WorkflowRun) -> &[&'a WorkflowRun] {
        self.children
            .get(run.run_id.as_str())
            .map_or(&[], Vec::as_slice)
    }

    /// It, or a run below it, has a question open or is paused.
    fn needs_person(&self, run: &WorkflowRun) -> bool {
        self.waits(run)
            || run.status == Status::Paused
            || self.below(run).iter().any(|child| self.needs_person(child))
    }

    fn held(&self, run: &WorkflowRun) -> bool {
        self.below(run).iter().any(|child| self.needs_person(child))
    }

    fn first_question(&self, run: &WorkflowRun) -> Option<&'a str> {
        let own = self.asks.get(run.run_id.as_str());
        own.and_then(|asks| asks.first().copied()).or_else(|| {
            let mut below = self.below(run).iter();
            below.find_map(|child| self.first_question(child))
        })
    }

    fn involves(&self, run: &WorkflowRun, workflow: &str) -> bool {
        run.workflow == workflow
            || self
                .below(run)
                .iter()
                .any(|child| self.involves(child, workflow))
    }
}

fn item(subject: Option<&WorkflowRunSubject>) -> Item {
    let Some(subject) = subject else {
        return Item::Work;
    };
    match subject.kind.as_str() {
        "pullRequest" => return Item::PullRequest,
        "issue" => return Item::Issue,
        _ => {}
    }
    let mut parts = subject
        .url
        .as_deref()
        .unwrap_or_default()
        .split(['/', '?', '#']);
    while let Some(part) = parts.next() {
        let of = match part {
            "pull" | "pulls" => Item::PullRequest,
            "issues" => Item::Issue,
            _ => continue,
        };
        let number = parts.clone().next().unwrap_or_default();
        if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) {
            return of;
        }
    }
    Item::Work
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// A count of the protocol, which has all its numbers as floats.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(super) fn whole(number: f64) -> u32 {
    number.max(0.0) as u32
}

/// The row of a run without its question.
fn run_row(run: &WorkflowRun, tree: &Tree<'_>) -> Row {
    let (word, tone) = state(run, tree.waits(run), tree.held(run));
    let ended = run.ended_at.is_some();
    let progress = run.progress.as_ref();
    // Only while it works: one that sleeps says so, not the step it last ran.
    let step = progress
        .and_then(|progress| progress.step.as_ref())
        .filter(|_| tone == Tone::Working && !ended);
    let updated = millis(&run.updated_at);
    let since = match (&run.ended_at, step) {
        (Some(ended), _) => millis(ended),
        (None, Some(step)) => millis(&step.started_at),
        (None, None) => updated,
    };
    Row {
        key: format!("run:{}", run.run_id),
        run_id: run.run_id.clone(),
        title: run.title.clone(),
        item: item(run.subject.as_ref()),
        phase: step.map_or_else(
            || word.to_owned(),
            |step| step.name.replace(['-', '_'], " "),
        ),
        tone,
        since,
        alive_at: (tone == Tone::Working && !ended).then_some(updated.max(since)),
        done: progress.map_or(0, |progress| whole(progress.done)),
        ended,
        question: None,
        answered: None,
    }
}

fn words(run: Option<&WorkflowRun>, title: &str) -> String {
    let mut words = title.to_lowercase();
    if let Some(run) = run {
        let tags = run.tags.iter().flatten().map(String::as_str);
        for more in [run.title.as_str(), run.workflow.as_str()]
            .into_iter()
            .chain(tags)
        {
            words.push('\n');
            words.push_str(&more.to_lowercase());
        }
    }
    words
}

impl Board {
    /// Works an update of the subscription in.
    pub fn apply(&mut self, update: WorkflowRunsUpdate) {
        match update {
            WorkflowRunsUpdate::WorkflowRunsSnapshot(list) => {
                self.loaded = true;
                self.workflows = list.workflows;
                self.runs = list
                    .runs
                    .into_iter()
                    .map(|run| (run.run_id.clone(), Arc::new(run)))
                    .collect();
                self.questions = list
                    .questions
                    .into_iter()
                    .map(|asked| (question_key(&asked.run_id, &asked.name), Arc::new(asked)))
                    .collect();
                self.problem = list
                    .definition
                    .as_ref()
                    .is_some_and(|state| state.problem.is_some());
                self.revision = list.definition.map_or(0, |state| whole(state.revision));
                self.unlisted = list.unlisted.map_or(0, |left| whole(left.questions));
            }
            WorkflowRunsUpdate::WorkflowRunsChange(change) => self.change(change),
        }
    }

    fn change(&mut self, change: WorkflowRunsChange) {
        let gone: HashSet<String> = change.removed.into_iter().collect();
        self.runs.retain(|id, _| !gone.contains(id));
        let mut moved = false;
        for run in change.runs {
            moved |= !self.runs.contains_key(&run.run_id);
            self.runs.insert(run.run_id.clone(), Arc::new(run));
        }
        if moved {
            // Stable: runs of one moment keep the order they came in.
            self.runs
                .sort_by(|_, a, _, b| b.started_at.cmp(&a.started_at));
        }
        for closed in &change.closed {
            self.questions
                .shift_remove(&question_key(&closed.run_id, &closed.name));
        }
        for asked in change.questions {
            let key = question_key(&asked.run_id, &asked.name);
            // Asked again under the same name: what was answered here was the one before.
            let again = self
                .answered
                .get(&key)
                .is_some_and(|held| held.entry.at != millis(&asked.asked_at));
            if again {
                self.answered.shift_remove(&key);
            }
            self.questions.insert(key, Arc::new(asked));
        }
        self.questions.sort_by(|a_key, a, b_key, b| {
            a.asked_at.cmp(&b.asked_at).then_with(|| a_key.cmp(b_key))
        });
        self.unlisted = change.unlisted.map_or(0, |left| whole(left.questions));
    }

    #[must_use]
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    #[must_use]
    pub fn run(&self, run_id: &str) -> Option<&Arc<WorkflowRun>> {
        self.runs.get(run_id)
    }

    /// The runs one invoked, as the list has them, in the order they started.
    pub fn children<'a>(&'a self, run_id: &'a str) -> impl Iterator<Item = &'a Arc<WorkflowRun>> {
        self.runs
            .values()
            .rev()
            .filter(move |run| run.parent_run_id.as_deref() == Some(run_id))
    }

    /// Whether a run, or one below it, waits for a person.
    #[must_use]
    pub fn needs_person(&self, run: &WorkflowRun) -> bool {
        self.tree().needs_person(run)
    }

    /// The questions a run has open, oldest first.
    pub fn questions<'a>(&'a self, run_id: &'a str) -> impl Iterator<Item = Question> + 'a {
        self.questions
            .values()
            .filter(move |asked| asked.run_id == run_id)
            .map(|asked| self.told(asked))
    }

    /// A question by its key: an open one, or one that was answered here.
    #[must_use]
    pub fn question(&self, key: &str) -> Option<Question> {
        let answered = || Some(self.answered.get(key)?.question.clone());
        self.questions
            .get(key)
            .map(|asked| self.told(asked))
            .or_else(answered)
    }

    /// Whether a question still waits for its answer.
    #[must_use]
    pub fn is_open(&self, key: &str) -> bool {
        self.questions.contains_key(key) && !self.answered.contains_key(key)
    }

    pub(super) fn told(&self, asked: &WorkflowQuestion) -> Question {
        question(asked, self.label(&self.kind_of(asked)))
    }

    fn tree(&self) -> Tree<'_> {
        let mut tree = Tree {
            asks: HashMap::new(),
            children: HashMap::new(),
            roots: Vec::new(),
        };
        for (key, asked) in &self.questions {
            tree.asks.entry(&asked.run_id).or_default().push(key);
        }
        for run in self.runs.values() {
            match run.parent_run_id.as_deref() {
                Some(parent) if parent != run.run_id && self.runs.contains_key(parent) => {
                    tree.children.entry(parent).or_default().push(run);
                }
                _ => tree.roots.push(run),
            }
        }
        for children in tree.children.values_mut() {
            children.reverse();
        }
        tree
    }

    /// The kind a question is listed under: its own when its workflow declares it.
    fn kind_of(&self, asked: &WorkflowQuestion) -> String {
        let kind = asked.kind.as_deref().unwrap_or(OTHER_KIND);
        let declared = self
            .workflows
            .iter()
            .flat_map(|workflow| workflow.asks.iter().flatten())
            .any(|declared| declared.kind == kind);
        (if declared { kind } else { OTHER_KIND }).to_owned()
    }

    fn label(&self, kind: &str) -> String {
        let declared = || {
            self.workflows
                .iter()
                .flat_map(|workflow| workflow.asks.iter().flatten())
                .find(|declared| declared.kind == kind)
        };
        match kind {
            OTHER_KIND => "Other".to_owned(),
            PAUSED_KIND => "Paused".to_owned(),
            _ => declared().map_or_else(|| kind.to_owned(), |declared| declared.label.clone()),
        }
    }

    /// Everything that waits for a person, in no order.
    fn waiting(&self, tree: &Tree<'_>) -> Vec<Entry> {
        let asked = self.questions.iter().map(|(key, asked)| {
            let run = self.runs.get(&asked.run_id).map(Arc::as_ref);
            self.entry(key, asked, run, tree)
        });
        let paused = self
            .runs
            .values()
            .filter(|run| run.status == Status::Paused && run.resumes_at.is_none())
            .filter(|run| !tree.waits(run))
            .map(|run| {
                let row = run_row(run, tree);
                Entry {
                    kind: PAUSED_KIND.to_owned(),
                    at: row.since,
                    words: words(Some(run), &row.title),
                    row,
                }
            });
        asked.chain(paused).collect()
    }

    fn entry(
        &self,
        key: &str,
        asked: &WorkflowQuestion,
        run: Option<&WorkflowRun>,
        tree: &Tree<'_>,
    ) -> Entry {
        let kind = self.kind_of(asked);
        let told = question(asked, self.label(&kind));
        let row = run.map(|run| run_row(run, tree)).unwrap_or_default();
        Entry {
            at: told.asked_at,
            words: words(run, &told.title),
            row: Row {
                key: key.to_owned(),
                run_id: asked.run_id.clone(),
                title: run.map_or_else(|| told.title.clone(), |run| run.title.clone()),
                phase: told.kind,
                tone: Tone::Input,
                since: told.asked_at,
                alive_at: None,
                question: Some(key.to_owned()),
                ..row
            },
            kind,
        }
    }

    /// Remembers that a question was answered here. Its row stays in what needs you, crossed
    /// out, so that the rows around it do not move.
    pub fn answer(&mut self, key: &str, choice: &str) {
        let Some(asked) = self.questions.get(key) else {
            return;
        };
        let tree = self.tree();
        let run = self.runs.get(&asked.run_id).map(Arc::as_ref);
        let mut entry = self.entry(key, asked, run, &tree);
        entry.row.answered = Some(choice.to_owned());
        entry.row.question = None;
        entry.row.tone = Tone::Quiet;
        entry.row.phase = choice.to_owned();
        let question = self.told(asked);
        self.answered
            .insert(key.to_owned(), Answered { entry, question });
    }

    /// Lets the rows of what was answered here go.
    pub fn forget_answers(&mut self) {
        self.answered.clear();
    }

    /// The lines a screen lists.
    #[must_use]
    pub fn rows(&self, filter: &Filter) -> Vec<Row> {
        let tree = self.tree();
        let wanted: Vec<String> = filter
            .text
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let matches = |words: &str| wanted.iter().all(|word| words.contains(word.as_str()));
        match filter.scope {
            Scope::NeedsYou => {
                let mut entries = self.waiting(&tree);
                entries.retain(|entry| !self.answered.contains_key(&entry.row.key));
                entries.extend(self.answered.values().map(|held| held.entry.clone()));
                entries.retain(|entry| {
                    filter.kind.as_ref().is_none_or(|kind| *kind == entry.kind)
                        && matches(&entry.words)
                });
                entries.sort_by(|a, b| {
                    let order = a.at.cmp(&b.at);
                    let order = if filter.newest_first {
                        order.reverse()
                    } else {
                        order
                    };
                    order.then_with(|| a.row.key.cmp(&b.row.key))
                });
                entries.into_iter().map(|entry| entry.row).collect()
            }
            Scope::All => {
                let mut runs: Vec<(u8, Reverse<i64>, &WorkflowRun)> = tree
                    .roots
                    .iter()
                    .filter(|run| filter.skipped || run.status != Status::Skipped)
                    .filter(|run| {
                        let workflow = filter.workflow.as_ref();
                        workflow.is_none_or(|workflow| tree.involves(run, workflow))
                    })
                    .map(|run| {
                        let place = match () {
                            () if tree.needs_person(run) => 0,
                            () if run.ended_at.is_none() => 1,
                            () => 2,
                        };
                        (place, Reverse(millis(&run.updated_at)), *run)
                    })
                    .collect();
                runs.sort_by_key(|(place, updated, _)| (*place, *updated));
                runs.into_iter()
                    .filter_map(|(_, _, run)| self.listed(run, &tree, &matches))
                    .collect()
            }
        }
    }

    /// A piece of work as a line of all runs, with the first question open in it.
    fn listed(
        &self,
        run: &WorkflowRun,
        tree: &Tree<'_>,
        matches: &impl Fn(&str) -> bool,
    ) -> Option<Row> {
        let mut row = run_row(run, tree);
        let asked = tree
            .first_question(run)
            .filter(|key| !self.answered.contains_key(*key))
            .and_then(|key| Some((key, self.questions.get(key)?)));
        let mut title = String::new();
        if let Some((key, asked)) = asked {
            let told = self.told(asked);
            row.phase = told.kind;
            row.tone = Tone::Input;
            row.since = told.asked_at;
            row.question = Some(key.to_owned());
            title = told.title;
        }
        matches(&words(Some(run), &title)).then_some(row)
    }

    #[must_use]
    pub fn facts(&self) -> Facts {
        let tree = self.tree();
        let mut counts: IndexMap<String, u32> = IndexMap::new();
        for workflow in &self.workflows {
            for declared in workflow.asks.iter().flatten() {
                counts.entry(declared.kind.clone()).or_default();
            }
        }
        for entry in self.waiting(&tree) {
            if !self.answered.contains_key(&entry.row.key) {
                *counts.entry(entry.kind).or_default() += 1;
            }
        }
        let waiting: u32 = counts.values().sum();
        let mut names: IndexMap<&str, bool> = IndexMap::new();
        for run in self.runs.values() {
            *names.entry(&run.workflow).or_default() |= run.ended_at.is_none();
        }
        names.sort_by(|a, a_active, b, b_active| b_active.cmp(a_active).then_with(|| a.cmp(b)));
        Facts {
            loaded: self.loaded,
            empty: self.runs.is_empty() && self.workflows.is_empty(),
            problem: self.problem,
            revision: self.revision,
            waiting: waiting + self.unlisted,
            skipped: count(
                tree.roots
                    .iter()
                    .filter(|run| run.status == Status::Skipped)
                    .count(),
            ),
            answered: count(self.answered.len()),
            kinds: counts
                .into_iter()
                .filter(|(_, count)| *count > 0)
                .map(|(kind, count)| Kind {
                    label: self.label(&kind),
                    kind,
                    count,
                })
                .collect(),
            workflows: names.into_keys().map(str::to_owned).collect(),
        }
    }
}
