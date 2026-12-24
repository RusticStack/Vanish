//! One run as a story: a line for every step that took time or involved somebody, steps that ran
//! at once together, and the quick ones between them folded into one line.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;
use vanish_contracts::{
    WorkflowRun, WorkflowRunDetail, WorkflowRunReference, WorkflowRunStatus as Status,
    WorkflowStep, WorkflowStepKind as StepKind, WorkflowStepStatus as StepStatus,
};

use super::board::{Board, whole};
use super::words::{
    Agent, Fact, Question, Tone, agent_said, beginning, facts, first_line, is_web, millis, now,
    preview, reference_label, state,
};

/// Steps shorter than this are bookkeeping between the parts of a run that take time.
const QUICK_MS: i64 = 1_000;
/// Who the server says answered when it was a person in a Vanish client.
const OWNER: &str = "Vanish client";
/// How much of what an agent said shows at first.
const SAID: usize = 320;
/// How many steps are named before a question.
const EVIDENCE: usize = 200;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LineKind {
    #[default]
    Step,
    /// Several steps too short to stand alone.
    Quick,
    /// The head of steps that ran at once; they follow it with `inside`.
    Fork,
    /// A question whose step has not arrived yet.
    Question,
    Pause,
    /// How the run ended, unless it finished.
    End,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LineTone {
    Working,
    Input,
    /// Under way without working: a sleep, a wait.
    Quiet,
    #[default]
    Done,
    Failed,
    Ended,
}

/// One line of the story.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    pub key: String,
    pub kind: LineKind,
    pub tone: LineTone,
    /// One of the steps of the fork above it.
    pub inside: bool,
    /// The last of them.
    pub last: bool,
    pub name: String,
    /// What came of it.
    pub note: Option<String>,
    /// What it does while it is under way.
    pub verb: Option<String>,
    pub wakes_at: Option<i64>,
    pub started_at: i64,
    /// None while it is under way.
    pub ended_at: Option<i64>,
    /// The workflow of the run it invoked.
    pub workflow: Option<String>,
    /// The agent that works on it.
    pub agent: Option<Agent>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CardKind {
    #[default]
    Step,
    Agent,
    Answer,
    Sleep,
    /// A wait for a signal, a run or a free place.
    Wait,
    Run,
    Quick,
    Pause,
    End,
}

/// What somebody answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    /// None when it was the person at a Vanish client.
    pub who: Option<String>,
    pub choice: String,
    pub reason: Option<String>,
    pub at: Option<i64>,
}

/// A step that is folded into a card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    pub facts: Vec<Fact>,
}

/// Everything about one line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Card {
    pub key: String,
    pub kind: CardKind,
    pub tone: LineTone,
    pub name: String,
    /// How it went, in a word or two.
    pub words: Option<String>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub wakes_at: Option<i64>,
    pub attempts: u32,
    /// Why it failed.
    pub problem: Option<String>,
    /// Markdown: what the agent said.
    pub said: Option<String>,
    /// Its beginning, when that is long.
    pub start: Option<String>,
    pub facts: Vec<Fact>,
    pub answer: Option<Answer>,
    pub agent: Option<Agent>,
    /// The run it invoked.
    pub run: Option<String>,
    pub workflow: Option<String>,
    /// The steps folded into it.
    pub steps: Vec<Step>,
    /// What it touched, when the run touched more than one thing.
    pub references: Vec<Reference>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ReferenceMark {
    #[default]
    Link,
    Thread,
    Issue,
    IssueClosed,
    PullRequest,
    PullRequestMerged,
    PullRequestClosed,
}

/// Something the run touched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reference {
    pub key: String,
    pub mark: ReferenceMark,
    pub label: String,
    /// Empty when it says no more than the label.
    pub title: String,
    pub url: Option<String>,
    pub thread: Option<String>,
}

/// Why a run is paused and what happens next.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pause {
    /// The step it stopped at.
    pub step: Option<String>,
    pub attempts: u32,
    pub reason: Option<String>,
    pub at: i64,
    /// When it goes on by itself.
    pub resumes_at: Option<i64>,
    /// Steps before it finished, and are not done again.
    pub kept: bool,
}

/// What stands above the story.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunHead {
    pub run_id: String,
    pub title: String,
    pub workflow: String,
    /// Its state.
    pub word: String,
    pub tone: Tone,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    /// Its version is not there any more, so it cannot go on.
    pub retired: bool,
    /// The run that invoked it, by id and title.
    pub parent: Option<(String, String)>,
    pub references: Vec<Reference>,
    pub questions: Vec<Question>,
    pub pause: Option<Pause>,
    /// The line whose card is worth reading first.
    pub shown: Option<String>,
}

/// One step before a question, in a line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evidence {
    pub name: String,
    pub text: String,
    pub failed: bool,
}

/// One run, told.
#[derive(Default)]
pub struct Story {
    head: RunHead,
    lines: Vec<Line>,
    told: Option<Told>,
}

/// What the story was told from.
struct Told {
    run: Arc<WorkflowRun>,
    detail: Arc<WorkflowRunDetail>,
    children: Vec<Child>,
}

struct Child {
    run: Arc<WorkflowRun>,
    word: &'static str,
    now: String,
}

/// A step that has a line of its own.
struct Beat<'a> {
    step: &'a WorkflowStep,
    child: Option<&'a Child>,
    start: i64,
    end: Option<i64>,
}

enum Part<'a> {
    Quick(Vec<&'a WorkflowStep>),
    Beats(Vec<Beat<'a>>),
}

fn open(step: &WorkflowStep) -> bool {
    step.status == StepStatus::Running
}

fn failed(step: &WorkflowStep) -> bool {
    step.status == StepStatus::Failed
}

fn key(step: &WorkflowStep) -> String {
    format!("step:{}", step.name)
}

fn quick_key(steps: &[&WorkflowStep]) -> String {
    format!("quick:{}", steps.first().map_or("", |step| &step.name))
}

fn text(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    (!text.trim().is_empty()).then(|| text.to_owned())
}

fn answer(result: Option<&Value>) -> Option<Answer> {
    let result = result?;
    Some(Answer {
        choice: result.get("choice")?.as_str()?.to_owned(),
        reason: text(result.get("reason")),
        who: text(result.get("answeredBy")).filter(|who| who != OWNER),
        at: text(result.get("answeredAt")).map(|at| millis(&at)),
    })
}

/// A finished question without an answer: who took it back, or that nobody answered.
fn unanswered(step: &WorkflowStep) -> String {
    let detail = step.detail.as_deref().unwrap_or_default().trim();
    if detail.starts_with("withdrawn") {
        detail.to_owned()
    } else {
        "nobody answered".to_owned()
    }
}

fn queued(step: &WorkflowStep) -> String {
    match step.ahead.map_or(0, whole) {
        0 => "queued, next in line".to_owned(),
        ahead => format!("queued, {ahead} ahead"),
    }
}

fn reference(touched: &WorkflowRunReference) -> Reference {
    let subject = vanish_contracts::WorkflowRunSubject {
        kind: touched.kind.clone(),
        key: touched.key.clone(),
        address: touched.address.clone(),
        title: touched.title.clone(),
        url: touched.url.clone(),
    };
    let label = reference_label(&subject);
    let state = touched.state.as_deref();
    let thread = (touched.kind == "thread").then(|| text(touched.address.get("threadId")));
    Reference {
        key: format!("{}:{}", touched.kind, touched.key),
        mark: match (touched.kind.as_str(), state) {
            ("thread", _) => ReferenceMark::Thread,
            ("issue", Some("closed")) => ReferenceMark::IssueClosed,
            ("issue", _) => ReferenceMark::Issue,
            ("pullRequest", Some("merged")) => ReferenceMark::PullRequestMerged,
            ("pullRequest", Some("closed")) => ReferenceMark::PullRequestClosed,
            ("pullRequest", _) => ReferenceMark::PullRequest,
            _ => ReferenceMark::Link,
        },
        title: subject.title.trim().to_owned(),
        label,
        url: subject.url.filter(|url| is_web(url)),
        thread: thread.flatten(),
    }
    .without_repeated_title()
}

impl Reference {
    fn without_repeated_title(mut self) -> Self {
        if self.title == self.label {
            self.title.clear();
        }
        self
    }
}

/// The steps in the parts they are told in.
fn parts<'a>(steps: &'a [WorkflowStep], children: &'a [Child]) -> Vec<Part<'a>> {
    let by_step: HashMap<&str, &Child> = children
        .iter()
        .filter_map(|child| Some((child.run.parent_step.as_deref()?, child)))
        .collect();
    let mut parts = Vec::new();
    // Until when the beats of the last part were under way; while one still is, everything after
    // it runs beside it.
    let mut until = Some(i64::MIN);
    for step in steps {
        // The step that started a run is told by the wait for that run.
        let starts = step.kind == StepKind::Step
            && step
                .name
                .strip_suffix("/start")
                .is_some_and(|name| by_step.contains_key(name));
        if starts {
            continue;
        }
        let start = millis(&step.started_at);
        let end = step.ended_at.as_deref().map(|at| millis(at).max(start));
        let quick = matches!(step.kind, StepKind::Step | StepKind::Queue)
            && step.status == StepStatus::Completed
            && step.attempts <= 1.0
            && end.is_some_and(|end| end - start < QUICK_MS);
        // Nobody wrote the step that takes a place in a pool: only a wait for one is told.
        if quick && step.kind == StepKind::Queue {
            continue;
        }
        if quick {
            match parts.last_mut() {
                Some(Part::Quick(steps)) => steps.push(step),
                _ => parts.push(Part::Quick(vec![step])),
            }
            continue;
        }
        let beat = Beat {
            child: (step.kind == StepKind::Wait)
                .then(|| by_step.get(step.name.as_str()).copied())
                .flatten(),
            step,
            start,
            end,
        };
        let open_end = if open(step) { None } else { end };
        match parts.last_mut() {
            Some(Part::Beats(beats)) if until.is_none_or(|until| start < until) => {
                beats.push(beat);
                until = until.zip(open_end).map(|(a, b)| a.max(b));
            }
            _ => {
                parts.push(Part::Beats(vec![beat]));
                until = open_end;
            }
        }
    }
    parts
}

fn beats<'a, 'b>(parts: &'b [Part<'a>]) -> impl DoubleEndedIterator<Item = &'b Beat<'a>> {
    parts.iter().flat_map(|part| match part {
        Part::Quick(_) => &[],
        Part::Beats(beats) => beats.as_slice(),
    })
}

/// The step a paused run stopped at: the last that failed, unless the run went on after it.
fn stopped_at<'a, 'b>(run: &WorkflowRun, parts: &'b [Part<'a>]) -> Option<&'b Beat<'a>> {
    if run.status != Status::Paused {
        return None;
    }
    let last = beats(parts).rev().find(|beat| failed(beat.step))?;
    let end = last.end.unwrap_or(last.start);
    let later = |step: &WorkflowStep, start: i64| step.name != last.step.name && start >= end;
    let went_on = parts.iter().any(|part| match part {
        Part::Quick(steps) => steps
            .iter()
            .any(|step| later(step, millis(&step.started_at))),
        Part::Beats(beats) => beats.iter().any(|beat| later(beat.step, beat.start)),
    });
    (!went_on).then_some(last)
}

fn quick_line(steps: &[&WorkflowStep]) -> Line {
    let names: Vec<&str> = steps
        .iter()
        .take(2)
        .map(|step| step.name.as_str())
        .collect();
    let names = names.join(" · ");
    Line {
        key: quick_key(steps),
        kind: LineKind::Quick,
        name: match steps.len() {
            0..=2 => names,
            more => format!("{names} and {} more", more - 2),
        },
        started_at: steps.first().map_or(0, |step| millis(&step.started_at)),
        ended_at: steps
            .last()
            .map(|step| millis(step.ended_at.as_deref().unwrap_or(&step.started_at))),
        ..Line::default()
    }
}

fn beat_line(beat: &Beat<'_>, asked: &[Question]) -> Line {
    let step = beat.step;
    let under = open(step);
    let asks = asked.iter().any(|question| question.name == step.name);
    let detail = step.detail.as_deref().unwrap_or_default();
    let verb = under.then(|| match step.kind {
        StepKind::Agent => Some("working".to_owned()),
        StepKind::Ask => asks.then(|| "Asks you".to_owned()),
        StepKind::Sleep => None,
        StepKind::Queue => Some(queued(step)),
        StepKind::Wait => Some(
            beat.child
                .map_or_else(|| "waiting".to_owned(), |child| child.now.clone()),
        ),
        StepKind::Step => Some("running".to_owned()),
    });
    let note = if failed(step) {
        Some(preview(if detail.is_empty() { "failed" } else { detail }))
    } else if under {
        None
    } else {
        match step.kind {
            StepKind::Agent => {
                let (said, _) = agent_said(step.result.as_ref(), step.said.as_deref());
                said.as_deref().map(preview)
            }
            StepKind::Ask => Some(answer(step.result.as_ref()).map_or_else(
                || unanswered(step),
                |answer| match &answer.who {
                    Some(who) => format!("{who} said {}", answer.choice),
                    None => format!("You said {}", answer.choice),
                },
            )),
            StepKind::Wait => beat.child.map(|child| child.now.clone()),
            StepKind::Sleep | StepKind::Queue => None,
            StepKind::Step => facts(step.result.as_ref())
                .first()
                .map(|fact| first_line(&fact.line()).to_owned()),
        }
    };
    let waits = matches!(
        step.kind,
        StepKind::Sleep | StepKind::Wait | StepKind::Queue
    );
    Line {
        key: key(step),
        tone: match () {
            () if failed(step) => LineTone::Failed,
            () if under && step.kind == StepKind::Ask => LineTone::Input,
            () if under && waits && beat.child.is_none() => LineTone::Quiet,
            () if under => LineTone::Working,
            () => LineTone::Done,
        },
        name: beat
            .child
            .map_or(step.name.trim_start_matches("@pool:"), |child| {
                &child.run.title
            })
            .to_owned(),
        note: note.filter(|note| !note.is_empty()),
        verb: verb.flatten(),
        wakes_at: (under && step.kind == StepKind::Sleep).then(|| millis(detail)),
        started_at: beat.start,
        ended_at: beat.end.filter(|_| !under),
        workflow: beat.child.map(|child| child.run.workflow.clone()),
        agent: agent(step),
        ..Line::default()
    }
}

fn agent(step: &WorkflowStep) -> Option<Agent> {
    Some(Agent {
        thread: step.thread_id.clone()?,
        environment: step.environment_id.clone(),
    })
}

/// The head of steps that ran at once.
fn fork_line(lines: &[Line]) -> Line {
    let running = lines.iter().filter(|line| line.ended_at.is_none()).count();
    let any = |tone: LineTone| lines.iter().any(|line| line.tone == tone);
    Line {
        key: format!("fork:{}", lines.first().map_or("", |line| &line.key)),
        kind: LineKind::Fork,
        tone: match () {
            () if any(LineTone::Input) => LineTone::Input,
            () if any(LineTone::Working) => LineTone::Working,
            () if running > 0 => LineTone::Quiet,
            () if any(LineTone::Failed) => LineTone::Failed,
            () => LineTone::Done,
        },
        name: format!("{} in parallel", lines.len()),
        verb: any(LineTone::Working).then(|| format!("{running} running")),
        started_at: lines.iter().map(|line| line.started_at).min().unwrap_or(0),
        ended_at: (running == 0)
            .then(|| lines.iter().filter_map(|line| line.ended_at).max())
            .flatten(),
        ..Line::default()
    }
}

fn end_word(status: Status) -> &'static str {
    match status {
        Status::Stopped => "Stopped",
        Status::Skipped => "Skipped",
        Status::Cancelled => "Cancelled",
        _ => "Finished",
    }
}

/// Which line's card says most: what led up to a question, where it failed, how it ended, or
/// what is under way.
fn worth_reading(run: &WorkflowRun, parts: &[Part<'_>], asked: &[Question]) -> Option<String> {
    let latest = |found: &dyn Fn(&WorkflowStep) -> bool| {
        beats(parts)
            .filter(|beat| found(beat.step))
            .max_by_key(|beat| beat.end)
            .map(|beat| key(beat.step))
    };
    if run.ended_at.is_some() {
        let end = Some("end".to_owned());
        if run.status != Status::Completed {
            return end;
        }
        // Its result, when that says more than the last answer; else the last agent's reply.
        let answered = beats(parts)
            .rev()
            .find(|beat| beat.step.kind == StepKind::Ask && !open(beat.step))
            .and_then(|beat| answer(beat.step.result.as_ref()));
        let says_more = match facts(run.result.as_ref()).as_slice() {
            [] => false,
            [only] => answered.is_none_or(|answer| answer.choice != only.value),
            _ => true,
        };
        if says_more {
            return end;
        }
        return latest(&|step| {
            step.kind == StepKind::Agent && step.status == StepStatus::Completed
        })
        .or(end);
    }
    if !asked.is_empty() {
        let quick = || {
            parts.iter().rev().find_map(|part| match part {
                Part::Quick(steps) => Some(quick_key(steps)),
                Part::Beats(_) => None,
            })
        };
        let spoke = |step: &WorkflowStep| step.kind == StepKind::Agent && !open(step);
        let did = beats(parts)
            .rev()
            .find(|beat| beat.step.kind == StepKind::Step && !open(beat.step));
        return latest(&spoke)
            .or_else(|| did.map(|beat| key(beat.step)))
            .or_else(quick);
    }
    if run.status == Status::Paused {
        return Some(
            stopped_at(run, parts).map_or_else(|| "pause".to_owned(), |beat| key(beat.step)),
        );
    }
    let running = beats(parts).rev().find(|beat| open(beat.step));
    running
        .or_else(|| beats(parts).next_back())
        .map(|beat| key(beat.step))
}

impl Story {
    /// Tells a run. The list's copies of it, of the runs it invoked and of its questions are used
    /// where they are newer than what was read.
    #[must_use]
    pub fn tell(detail: Arc<WorkflowRunDetail>, board: &Board) -> Self {
        let steps = detail.steps.as_slice();
        let listed = board.run(&detail.run.run_id);
        let run = match listed {
            Some(listed) if listed.updated_at >= detail.run.updated_at => Arc::clone(listed),
            _ => Arc::new(detail.run.clone()),
        };
        let asked: Vec<Question> = if listed.is_some() {
            let open = board.questions(&run.run_id);
            open.filter(|asked| board.is_open(&asked.key)).collect()
        } else {
            let asked = detail.questions.iter().flatten();
            asked.map(|asked| board.told(asked)).collect()
        };
        let read = detail.children.iter().flatten().cloned().map(Arc::new);
        let mut runs: indexmap::IndexMap<String, Arc<WorkflowRun>> =
            read.map(|child| (child.run_id.clone(), child)).collect();
        for child in board.children(&run.run_id) {
            runs.insert(child.run_id.clone(), Arc::clone(child));
        }
        let children: Vec<Child> = runs
            .into_values()
            .map(|child| {
                let asks = board.questions(&child.run_id).next();
                let held = board.needs_person(&child);
                Child {
                    word: state(&child, asks.is_some(), held).0,
                    now: now(&child, asks.as_ref().map(|asked| asked.title.as_str())),
                    run: child,
                }
            })
            .collect();

        let parts = parts(steps, &children);
        let mut lines = Vec::new();
        for part in &parts {
            match part {
                Part::Quick(steps) => lines.push(quick_line(steps)),
                Part::Beats(beats) => {
                    let mut told: Vec<Line> =
                        beats.iter().map(|beat| beat_line(beat, &asked)).collect();
                    if told.len() > 1 {
                        lines.push(fork_line(&told));
                        for line in &mut told {
                            line.inside = true;
                        }
                        if let Some(last) = told.last_mut() {
                            last.last = true;
                        }
                    }
                    lines.append(&mut told);
                }
            }
        }
        let asking = |name: &str| {
            beats(&parts).any(|beat| {
                beat.step.kind == StepKind::Ask && open(beat.step) && beat.step.name == name
            })
        };
        for question in asked.iter().filter(|question| !asking(&question.name)) {
            lines.push(Line {
                key: format!("question:{}", question.name),
                kind: LineKind::Question,
                tone: LineTone::Input,
                name: question.name.clone(),
                verb: Some("Asks you".to_owned()),
                started_at: question.asked_at,
                ..Line::default()
            });
        }
        let stopped = stopped_at(&run, &parts);
        let updated = millis(&run.updated_at);
        let ended_at = run.ended_at.as_deref().map(millis);
        let pause = (run.status == Status::Paused).then(|| Pause {
            step: stopped.map(|beat| beat.step.name.clone()),
            attempts: stopped.map_or_else(|| whole(run.pauses), |beat| whole(beat.step.attempts)),
            reason: stopped
                .and_then(|beat| beat.step.detail.clone())
                .or_else(|| run.detail.clone()),
            at: updated,
            resumes_at: run.resumes_at.as_deref().map(millis),
            kept: steps
                .iter()
                .any(|step| step.status == StepStatus::Completed),
        });
        if pause.is_some() && stopped.is_none() {
            lines.push(Line {
                key: "pause".to_owned(),
                kind: LineKind::Pause,
                tone: LineTone::Failed,
                name: "Paused".to_owned(),
                started_at: updated,
                ended_at: Some(updated),
                ..Line::default()
            });
        }
        if let Some(ended_at) = ended_at.filter(|_| run.status != Status::Completed) {
            lines.push(Line {
                key: "end".to_owned(),
                kind: LineKind::End,
                tone: LineTone::Ended,
                name: end_word(run.status).to_owned(),
                note: run.detail.as_deref().map(|why| first_line(why).to_owned()),
                started_at: ended_at,
                ended_at: Some(ended_at),
                ..Line::default()
            });
        }
        let held = children.iter().any(|child| board.needs_person(&child.run));
        let (word, tone) = state(&run, !asked.is_empty(), held);
        let head = RunHead {
            run_id: run.run_id.clone(),
            title: run.title.clone(),
            workflow: run.workflow.clone(),
            word: word.to_owned(),
            tone,
            started_at: millis(&run.started_at),
            ended_at,
            retired: run.retired,
            parent: run.parent_run_id.clone().map(|id| {
                let title = board
                    .run(&id)
                    .map_or_else(|| "another run".to_owned(), |parent| parent.title.clone());
                (id, title)
            }),
            references: detail.references.iter().map(reference).collect(),
            shown: worth_reading(&run, &parts, &asked),
            questions: asked,
            pause,
        };
        drop(parts);
        Self {
            head,
            lines,
            told: Some(Told {
                run,
                detail,
                children,
            }),
        }
    }

    #[must_use]
    pub fn head(&self) -> &RunHead {
        &self.head
    }

    #[must_use]
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// Everything about a line; for a run that finished also about `end`, which has no line.
    #[must_use]
    pub fn card(&self, wanted: &str) -> Option<Card> {
        let told = self.told.as_ref()?;
        let run = &told.run;
        if wanted == "end" {
            let ended_at = self.head.ended_at?;
            let completed = run.status == Status::Completed;
            return Some(Card {
                key: wanted.to_owned(),
                kind: CardKind::End,
                tone: if completed {
                    LineTone::Done
                } else {
                    LineTone::Ended
                },
                name: end_word(run.status).to_owned(),
                started_at: ended_at,
                ended_at: Some(ended_at),
                problem: run.detail.clone().filter(|_| !completed),
                facts: facts(run.result.as_ref()),
                ..Card::default()
            });
        }
        if wanted == "pause" {
            return Some(Card {
                key: wanted.to_owned(),
                kind: CardKind::Pause,
                tone: LineTone::Failed,
                name: "Paused".to_owned(),
                problem: self.head.pause.as_ref()?.reason.clone(),
                ..Card::default()
            });
        }
        let parts = parts(&told.detail.steps, &told.children);
        if wanted.starts_with("quick:") {
            return parts.iter().find_map(|part| match part {
                Part::Quick(steps) if quick_key(steps) == wanted => Some(Card {
                    key: wanted.to_owned(),
                    kind: CardKind::Quick,
                    name: "Quick steps".to_owned(),
                    steps: steps
                        .iter()
                        .map(|step| Step {
                            name: step.name.clone(),
                            facts: facts(step.result.as_ref()),
                        })
                        .collect(),
                    ..Card::default()
                }),
                _ => None,
            });
        }
        let name = wanted.strip_prefix("step:")?;
        let beat = beats(&parts).find(|beat| beat.step.name == name)?;
        Some(self.beat_card(beat, &told.detail.references))
    }

    fn beat_card(&self, beat: &Beat<'_>, references: &[WorkflowRunReference]) -> Card {
        let step = beat.step;
        let line = beat_line(beat, &self.head.questions);
        let under = open(step);
        let past = |done: &str| (!under).then(|| done.to_owned());
        let failed = failed(step);
        let mut card = Card {
            key: line.key,
            tone: line.tone,
            name: line.name,
            started_at: line.started_at,
            ended_at: line.ended_at,
            wakes_at: line.wakes_at,
            attempts: whole(step.attempts),
            problem: step.detail.clone().filter(|_| failed),
            agent: line.agent,
            workflow: line.workflow,
            words: failed.then(|| "failed".to_owned()),
            // With one reference the head already says it.
            references: references
                .iter()
                .filter(|touched| references.len() > 1 && touched.steps.contains(&step.name))
                .map(reference)
                .collect(),
            ..Card::default()
        };
        match step.kind {
            StepKind::Agent => {
                card.kind = CardKind::Agent;
                (card.said, card.facts) = agent_said(step.result.as_ref(), step.said.as_deref());
                card.start = card.said.as_deref().and_then(|said| beginning(said, SAID));
                card.words = card.words.or_else(|| under.then(|| "working".to_owned()));
            }
            StepKind::Ask => {
                card.kind = CardKind::Answer;
                card.answer = answer(step.result.as_ref());
                if card.answer.is_none() && !under {
                    card.words = Some(unanswered(step));
                    card.problem = None;
                }
            }
            StepKind::Sleep => {
                card.kind = CardKind::Sleep;
                card.words = card.words.or_else(|| past("slept"));
            }
            StepKind::Queue => {
                card.kind = CardKind::Wait;
                card.words = Some(if under {
                    queued(step)
                } else {
                    "queued".to_owned()
                });
            }
            StepKind::Wait => match beat.child {
                Some(child) => {
                    card.kind = CardKind::Run;
                    card.run = Some(child.run.run_id.clone());
                    card.words = Some(format!("{} · {}", child.word, child.now));
                    card.problem = None;
                }
                None => {
                    card.kind = CardKind::Wait;
                    card.words = card.words.or_else(|| past("waited"));
                    card.facts = facts(step.result.as_ref());
                }
            },
            StepKind::Step => {
                card.words = card.words.or_else(|| under.then(|| "running".to_owned()));
                card.facts = facts(step.result.as_ref());
            }
        }
        card
    }

    /// What the run did before it asked, a line for each step.
    #[must_use]
    pub fn evidence(&self) -> Vec<Evidence> {
        let steps = self.told.iter().flat_map(|told| &told.detail.steps);
        let done: Vec<&WorkflowStep> = steps
            .filter(|step| !matches!(step.kind, StepKind::Ask | StepKind::Queue))
            .collect();
        let from = done.len().saturating_sub(EVIDENCE);
        done.into_iter()
            .skip(from)
            .map(|step| {
                let result = || {
                    let facts = facts(step.result.as_ref());
                    let lines: Vec<String> = facts.iter().map(Fact::line).collect();
                    lines.join(", ")
                };
                let mut text = step.said.as_deref().map_or_else(result, preview);
                if failed(step)
                    && let Some(why) = &step.detail
                {
                    first_line(why).clone_into(&mut text);
                }
                if text.is_empty() {
                    text = match step.status {
                        StepStatus::Running => "running",
                        StepStatus::Completed => "done",
                        StepStatus::Failed => "failed",
                    }
                    .to_owned();
                }
                Evidence {
                    name: step.name.clone(),
                    text: first_line(&text).to_owned(),
                    failed: failed(step),
                }
            })
            .collect()
    }
}
