//! What TSX sees of workflows. Times are epoch milliseconds.

use nsh_core::prelude::*;
use vanish_client::contracts;
use vanish_client::workflows as told;

/// The same words as an enum of `vanish-client`, for TSX.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident of $from:ident { $($(#[$about:meta])* $word:ident,)+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
        pub enum $name { $($(#[$about])* $word,)+ }

        impl From<told::$from> for $name {
            fn from(word: told::$from) -> Self {
                match word { $(told::$from::$word => Self::$word,)+ }
            }
        }
    };
}

words! {
    /// What a state means for the person who looks at it.
    WorkflowTone of Tone {
        /// It waits for them.
        Input,
        Failed,
        Working,
        Quiet,
        Done,
    }
}

words! {
    /// What a run is about.
    WorkflowItem of Item { Work, Issue, PullRequest, }
}

words! {
    /// What a line of a run tells.
    WorkflowLineKind of LineKind {
        Step,
        /// Several steps too short to stand alone.
        Quick,
        /// The head of steps that ran at once.
        Fork,
        Question,
        Pause,
        End,
    }
}

words! {
    /// How a line is doing.
    WorkflowLineTone of LineTone {
        Working,
        Input,
        /// Under way without working: a sleep, a wait.
        Quiet,
        Done,
        Failed,
        Ended,
    }
}

words! {
    /// What a card tells about.
    WorkflowCardKind of CardKind { Step, Agent, Answer, Sleep, Wait, Run, Quick, Pause, End, }
}

words! {
    /// The mark of something a run touched.
    WorkflowReferenceMark of ReferenceMark {
        Link,
        Thread,
        Issue,
        IssueClosed,
        PullRequest,
        PullRequestMerged,
        PullRequestClosed,
    }
}

/// Whether a server's list can be shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum WorkflowListState {
    #[default]
    Loading,
    /// Workflows are turned off on this server.
    Off,
    Shown,
}

/// A time as JavaScript has it: whole up to the year 287396.
#[allow(clippy::cast_precision_loss)]
fn time(at: i64) -> f64 {
    at as f64
}

fn all<A, B: From<A>>(list: Vec<A>) -> Vec<B> {
    list.into_iter().map(B::from).collect()
}

/// Which rows are listed.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowFilter {
    /// Every run, instead of what waits for a person.
    pub all_runs: bool,
    /// Words that all have to be in the title, the workflow or a tag.
    pub text: String,
    /// Of what waits: one kind.
    pub kind: Option<String>,
    /// Of what waits: the newest first.
    pub newest_first: bool,
    /// Of all runs: one workflow.
    pub workflow: Option<String>,
    /// Of all runs: also those that were skipped.
    pub skipped: bool,
}

impl From<WorkflowFilter> for told::Filter {
    fn from(filter: WorkflowFilter) -> Self {
        Self {
            scope: if filter.all_runs {
                told::Scope::All
            } else {
                told::Scope::NeedsYou
            },
            text: filter.text,
            kind: filter.kind,
            newest_first: filter.newest_first,
            workflow: filter.workflow,
            skipped: filter.skipped,
        }
    }
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct WorkflowRow {
    /// Its run.
    pub run_id: String,
    /// What the work is called.
    pub title: String,
    /// What the work is about.
    pub item: WorkflowItem,
    /// The step it is at, its state, or the kind of its question.
    pub phase: String,
    /// What that means.
    pub tone: WorkflowTone,
    /// Since when.
    pub since: f64,
    /// While it works: when it last gave a sign of life.
    pub alive_at: Option<f64>,
    /// How many of its steps are done.
    pub done: u32,
    /// It is over.
    pub ended: bool,
    /// The key of the open question on it.
    pub question: Option<String>,
    /// What was answered here a moment ago.
    pub answered: Option<String>,
}

impl From<told::Row> for WorkflowRow {
    fn from(row: told::Row) -> Self {
        Self {
            run_id: row.run_id,
            title: row.title,
            item: row.item.into(),
            phase: row.phase,
            tone: row.tone.into(),
            since: time(row.since),
            alive_at: row.alive_at.map(time),
            done: row.done,
            ended: row.ended,
            question: row.question,
            answered: row.answered,
        }
    }
}

/// A kind of what waits, and how much of it does.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowKind {
    /// For the filter.
    pub kind: String,
    /// Its name.
    pub label: String,
    /// How many wait.
    pub count: u32,
}

/// What the page says around the list.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowFacts {
    /// Whether there is a list.
    pub state: WorkflowListState,
    /// The server is not connected.
    pub away: bool,
    /// Why the list does not go on.
    pub error: Option<String>,
    /// The server has neither runs nor workflows.
    pub empty: bool,
    /// A file is not what runs.
    pub problem: bool,
    /// Another one whenever the files were loaded or found wrong.
    pub revision: u32,
    /// What waits for a person.
    pub waiting: u32,
    /// Runs that were skipped.
    pub skipped: u32,
    /// Questions answered here.
    pub answered: u32,
    /// The kinds of what waits.
    pub kinds: Vec<WorkflowKind>,
    /// The workflows that have run.
    pub workflows: Vec<String>,
}

impl WorkflowFacts {
    pub(super) fn new(
        facts: told::Facts,
        state: WorkflowListState,
        away: bool,
        error: Option<String>,
    ) -> Self {
        let kinds = facts.kinds.into_iter().map(|kind| WorkflowKind {
            kind: kind.kind,
            label: kind.label,
            count: kind.count,
        });
        Self {
            state,
            away,
            error,
            empty: facts.empty,
            problem: facts.problem,
            revision: facts.revision,
            waiting: facts.waiting,
            skipped: facts.skipped,
            answered: facts.answered,
            kinds: kinds.collect(),
            workflows: facts.workflows,
        }
    }
}

/// One choice of a question.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowChoice {
    /// The choice.
    pub value: String,
    /// What picking it does.
    pub description: Option<String>,
    /// It is refused without a reason.
    pub needs_reason: bool,
}

/// A page to look at.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowLink {
    /// Its name.
    pub label: String,
    /// Its address.
    pub url: String,
}

/// The chat of an agent.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowAgent {
    /// The chat.
    pub thread: String,
    /// The server it is on, when it is another one.
    pub environment: Option<String>,
}

impl From<told::Agent> for WorkflowAgent {
    fn from(agent: told::Agent) -> Self {
        Self {
            thread: agent.thread,
            environment: agent.environment,
        }
    }
}

/// A question of a run.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowQuestion {
    /// Names it among the questions of a server.
    pub key: String,
    /// The run that asks.
    pub run_id: String,
    /// Its name in the workflow.
    pub name: String,
    /// What is asked.
    pub title: String,
    /// More about it, in Markdown.
    pub body: Option<String>,
    /// What can be answered.
    pub choices: Vec<WorkflowChoice>,
    /// Pages to look at first.
    pub links: Vec<WorkflowLink>,
    /// What the workflow calls this kind of question.
    pub kind: String,
    /// When it was asked.
    pub asked_at: f64,
    /// The agent whose work it is about.
    pub agent: Option<WorkflowAgent>,
    /// It still waits for its answer.
    pub open: bool,
}

impl WorkflowQuestion {
    pub(super) fn new(question: told::Question, open: bool) -> Self {
        let choices = question.choices.into_iter().map(|choice| WorkflowChoice {
            value: choice.value,
            description: choice.description,
            needs_reason: choice.needs_reason,
        });
        let links = question.links.into_iter().map(|link| WorkflowLink {
            label: link.label,
            url: link.url,
        });
        Self {
            choices: choices.collect(),
            links: links.collect(),
            key: question.key,
            run_id: question.run_id,
            name: question.name,
            title: question.title,
            body: question.body,
            kind: question.kind,
            asked_at: time(question.asked_at),
            agent: question.agent.map(WorkflowAgent::from),
            open,
        }
    }
}

/// Something a run touched.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct WorkflowReference {
    /// Names it among those of the run.
    pub key: String,
    /// What it is.
    pub mark: WorkflowReferenceMark,
    /// What people call it.
    pub label: String,
    /// Its title, unless the label says it.
    pub title: String,
    /// Its page.
    pub url: Option<String>,
    /// The chat it is.
    pub thread: Option<String>,
}

impl From<told::Reference> for WorkflowReference {
    fn from(reference: told::Reference) -> Self {
        Self {
            key: reference.key,
            mark: reference.mark.into(),
            label: reference.label,
            title: reference.title,
            url: reference.url,
            thread: reference.thread,
        }
    }
}

/// Why a run is paused and what happens next.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowPause {
    /// The step it stopped at.
    pub step: Option<String>,
    /// How often that was tried.
    pub attempts: u32,
    /// What went wrong.
    pub reason: Option<String>,
    /// Since when.
    pub at: f64,
    /// When it goes on by itself.
    pub resumes_at: Option<f64>,
    /// Steps before it finished, and are not done again.
    pub kept: bool,
}

/// What stands above a run.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct WorkflowRunHead {
    /// The run.
    pub run_id: String,
    /// What the work is called.
    pub title: String,
    /// Its workflow.
    pub workflow: String,
    /// Its version is not there any more, so it cannot go on.
    pub retired: bool,
    /// Its state.
    pub word: String,
    /// What that means.
    pub tone: WorkflowTone,
    /// When it started.
    pub started_at: f64,
    /// When it ended.
    pub ended_at: Option<f64>,
    /// The run that invoked it.
    pub parent: Option<String>,
    /// What that one is called.
    pub parent_title: Option<String>,
    /// What it touched.
    pub references: Vec<WorkflowReference>,
    /// Its open questions, oldest first.
    pub questions: Vec<WorkflowQuestion>,
    /// Why it is paused, while it is.
    pub pause: Option<WorkflowPause>,
    /// The line whose card is worth reading first.
    pub shown: Option<String>,
}

impl From<told::RunHead> for WorkflowRunHead {
    fn from(head: told::RunHead) -> Self {
        let (parent, parent_title) = head.parent.unzip();
        let questions = head.questions.into_iter();
        Self {
            run_id: head.run_id,
            title: head.title,
            workflow: head.workflow,
            retired: head.retired,
            word: head.word,
            tone: head.tone.into(),
            started_at: time(head.started_at),
            ended_at: head.ended_at.map(time),
            parent,
            parent_title,
            references: all(head.references),
            questions: questions
                .map(|question| WorkflowQuestion::new(question, true))
                .collect(),
            pause: head.pause.map(|pause| WorkflowPause {
                step: pause.step,
                attempts: pause.attempts,
                reason: pause.reason,
                at: time(pause.at),
                resumes_at: pause.resumes_at.map(time),
                kept: pause.kept,
            }),
            shown: head.shown,
        }
    }
}

/// A run as far as it was read.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowRunState {
    /// What stands above it, once it was read.
    pub head: Option<WorkflowRunHead>,
    /// Why it could not be read the last time.
    pub error: Option<String>,
    /// How often its steps were read: the cards may say something new.
    pub reads: u32,
}

/// One line of a run.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct WorkflowLine {
    /// What it tells.
    pub kind: WorkflowLineKind,
    /// How it is doing.
    pub tone: WorkflowLineTone,
    /// One of the steps of the fork above it.
    pub inside: bool,
    /// The last of them.
    pub last: bool,
    /// Its name.
    pub name: String,
    /// What came of it.
    pub note: Option<String>,
    /// What it does while it is under way.
    pub verb: Option<String>,
    /// When its sleep ends.
    pub wakes_at: Option<f64>,
    /// When it started.
    pub started_at: f64,
    /// When it ended; null while it is under way.
    pub ended_at: Option<f64>,
    /// The workflow of the run it invoked.
    pub workflow: Option<String>,
    /// The agent that works on it.
    pub agent: Option<WorkflowAgent>,
}

impl From<told::Line> for WorkflowLine {
    fn from(line: told::Line) -> Self {
        Self {
            kind: line.kind.into(),
            tone: line.tone.into(),
            inside: line.inside,
            last: line.last,
            name: line.name,
            note: line.note,
            verb: line.verb,
            wakes_at: line.wakes_at.map(time),
            started_at: time(line.started_at),
            ended_at: line.ended_at.map(time),
            workflow: line.workflow,
            agent: line.agent.map(WorkflowAgent::from),
        }
    }
}

/// A value with its name.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowFact {
    /// Its name, when it has one.
    pub label: Option<String>,
    /// The value.
    pub value: String,
}

impl From<told::Fact> for WorkflowFact {
    fn from(fact: told::Fact) -> Self {
        Self {
            label: fact.label,
            value: fact.value,
        }
    }
}

/// What somebody answered.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowAnswer {
    /// Who, when it was not the person at a Vanish client.
    pub who: Option<String>,
    /// The choice.
    pub choice: String,
    /// Why.
    pub reason: Option<String>,
    /// When.
    pub at: Option<f64>,
}

/// A step that is folded into a card.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowQuickStep {
    /// Its name.
    pub name: String,
    /// What it left behind.
    pub facts: Vec<WorkflowFact>,
}

/// Everything about one line of a run.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct WorkflowCard {
    /// Its line.
    pub key: String,
    /// What it tells about.
    pub kind: WorkflowCardKind,
    /// How it is doing.
    pub tone: WorkflowLineTone,
    /// Its name.
    pub name: String,
    /// How it went, in a word or two.
    pub words: Option<String>,
    /// When it started.
    pub started_at: f64,
    /// When it ended; null while it is under way.
    pub ended_at: Option<f64>,
    /// When its sleep ends.
    pub wakes_at: Option<f64>,
    /// How often it was tried.
    pub attempts: u32,
    /// Why it failed.
    pub problem: Option<String>,
    /// What the agent said, in Markdown.
    pub said: Option<String>,
    /// Its beginning, when that is long.
    pub start: Option<String>,
    /// What it left behind.
    pub facts: Vec<WorkflowFact>,
    /// What was answered.
    pub answer: Option<WorkflowAnswer>,
    /// The agent that worked on it.
    pub agent: Option<WorkflowAgent>,
    /// The run it invoked.
    pub run: Option<String>,
    /// The workflow of that run.
    pub workflow: Option<String>,
    /// The steps folded into it.
    pub steps: Vec<WorkflowQuickStep>,
    /// What it touched, when the run touched more than one thing.
    pub references: Vec<WorkflowReference>,
}

impl From<told::Card> for WorkflowCard {
    fn from(card: told::Card) -> Self {
        let steps = card.steps.into_iter().map(|step| WorkflowQuickStep {
            name: step.name,
            facts: all(step.facts),
        });
        Self {
            key: card.key,
            kind: card.kind.into(),
            tone: card.tone.into(),
            name: card.name,
            words: card.words,
            started_at: time(card.started_at),
            ended_at: card.ended_at.map(time),
            wakes_at: card.wakes_at.map(time),
            attempts: card.attempts,
            problem: card.problem,
            said: card.said,
            start: card.start,
            facts: all(card.facts),
            answer: card.answer.map(|answer| WorkflowAnswer {
                who: answer.who,
                choice: answer.choice,
                reason: answer.reason,
                at: answer.at.map(time),
            }),
            agent: card.agent.map(WorkflowAgent::from),
            run: card.run,
            workflow: card.workflow,
            steps: steps.collect(),
            references: all(card.references),
        }
    }
}

/// One step before a question.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowEvidence {
    /// Its name.
    pub name: String,
    /// What came of it.
    pub text: String,
    /// It failed.
    pub failed: bool,
}

impl From<told::Evidence> for WorkflowEvidence {
    fn from(evidence: told::Evidence) -> Self {
        Self {
            name: evidence.name,
            text: evidence.text,
            failed: evidence.failed,
        }
    }
}

/// What is wrong with a file.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowProblem {
    /// In the server's words.
    pub message: String,
    /// The line it is about, from 1.
    pub line: Option<u32>,
}

impl From<contracts::WorkflowDefinitionProblem> for WorkflowProblem {
    fn from(problem: contracts::WorkflowDefinitionProblem) -> Self {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let line = problem
            .line
            .filter(|line| (1.0..=f64::from(u32::MAX)).contains(line))
            .map(|line| line as u32);
        Self {
            message: problem.message,
            line,
        }
    }
}

/// A file that defines workflows.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowFile {
    /// Its name in the folder.
    pub name: String,
    /// What is in it.
    pub source: String,
    /// The workflows it defines.
    pub workflows: Vec<String>,
    /// Why it does not load.
    pub problems: Vec<WorkflowProblem>,
}

/// The files that define a server's workflows.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowFiles {
    /// Their folder.
    pub directory: String,
    /// The files.
    pub files: Vec<WorkflowFile>,
    /// Why they do not fit together.
    pub problems: Vec<WorkflowProblem>,
}

impl From<contracts::WorkflowDefinitionFiles> for WorkflowFiles {
    fn from(read: contracts::WorkflowDefinitionFiles) -> Self {
        let files = read.files.into_iter().map(|file| WorkflowFile {
            name: file.name,
            source: file.source,
            workflows: file.workflows,
            problems: all(file.problems),
        });
        Self {
            directory: read.directory,
            files: files.collect(),
            problems: all(read.problems),
        }
    }
}

/// What came of saving or deleting a file.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct WorkflowFileChange {
    /// The file on the server is another one now.
    pub changed: bool,
    /// Why it was refused, or why it does not run yet.
    pub problems: Vec<WorkflowProblem>,
}

impl From<contracts::WorkflowDefinitionChangeResult> for WorkflowFileChange {
    fn from(result: contracts::WorkflowDefinitionChangeResult) -> Self {
        Self {
            changed: result.changed,
            problems: all(result.problems),
        }
    }
}
