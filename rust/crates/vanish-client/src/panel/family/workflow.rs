//! A workflow: its phases and the agents that work in them.

use std::borrow::Cow;
use std::collections::BTreeMap;

use vanish_contracts::{
    OrchestrationV2TurnItemStatus as Status, OrchestrationV2WorkflowAgent as WorkflowAgent,
    OrchestrationV2WorkflowAgentState as State,
};

use super::card::Around;
use super::progress::{Progress, is_active, is_settled, label, timing, tone};
use super::text::usage;
use super::{Card, Kind, Row, Timing, Toggled, Tone};
use crate::chat::Subagent;

/// One agent of a workflow.
pub(super) struct Member<'a> {
    agent: &'a WorkflowAgent,
    pub status: Status,
    started: Option<i64>,
    ended: Option<i64>,
}

impl<'a> Member<'a> {
    fn new(agent: &'a WorkflowAgent, workflow: &Progress) -> Self {
        let status = match agent.state {
            // Nothing goes on once the workflow itself has ended.
            State::Queued | State::Running if is_settled(workflow.status) => workflow.status,
            State::Queued => Status::Pending,
            _ if agent.stopped == Some(true) => Status::Cancelled,
            State::Running => Status::Running,
            State::Completed => Status::Completed,
            State::Failed => Status::Failed,
        };
        let at = |millis: Option<u64>| i64::try_from(millis?).ok();
        let started = at(agent.started_at);
        let ended = || {
            at(agent.completed_at)
                .or_else(|| Some(started? + at(agent.duration_ms)?))
                .or(workflow.ended)
        };
        Self {
            agent,
            status,
            started,
            ended: is_settled(status).then(ended).flatten(),
        }
    }

    pub fn chat(&self) -> Option<&'a str> {
        self.agent.child_thread_id.as_ref().map(|id| id.as_str())
    }

    pub fn result(&self) -> Option<&'a str> {
        self.agent.result.as_deref()
    }

    /// What it was told to do: a workflow reports nothing else about work in progress.
    pub fn task(&self) -> Option<&'a str> {
        self.agent.prompt.as_deref()
    }
}

struct Phase<'a> {
    index: u64,
    title: Cow<'a, str>,
    members: Vec<Member<'a>>,
}

impl Phase<'_> {
    fn is_running(&self) -> bool {
        self.members.iter().any(|member| is_active(member.status))
    }

    fn settled(&self) -> usize {
        let settled = |member: &&Member| is_settled(member.status);
        self.members.iter().filter(settled).count()
    }

    fn standing(&self) -> (&'static str, Tone) {
        let any = |wanted: &[Status]| {
            let mut members = self.members.iter();
            members.any(|member| wanted.contains(&member.status))
        };
        if self.is_running() {
            ("Running", Tone::Busy)
        } else if any(&[Status::Failed]) {
            ("Failed", Tone::Failed)
        } else if any(&[Status::Cancelled, Status::Interrupted]) {
            ("Stopped", Tone::Quiet)
        } else {
            ("Done", Tone::Done)
        }
    }

    fn timing(&self) -> Option<Timing> {
        let started = self
            .members
            .iter()
            .filter_map(|member| member.started)
            .min();
        let ended = self.members.iter().filter_map(|member| member.ended).max();
        let status = if self.is_running() {
            Status::Running
        } else {
            Status::Completed
        };
        timing(status, started, ended)
    }
}

pub(super) struct Workflow<'a> {
    pub name: Option<&'a str>,
    phases: Vec<Phase<'a>>,
    /// Agents outside of any phase.
    loose: Vec<Member<'a>>,
}

/// How the rows below a workflow are made.
pub(super) struct Below<'a, 'b> {
    pub around: &'b Around<'a>,
    pub toggled: &'b Toggled,
    /// The key of the workflow's row.
    pub key: &'b str,
    pub agent: &'a Subagent,
    pub account: &'b str,
    pub driver: Option<&'b str>,
    /// How far the rows are indented.
    pub depth: usize,
    /// What a member's row says about its work.
    pub detail: fn(&Member) -> Option<String>,
}

impl<'a> Workflow<'a> {
    /// The workflow an agent runs, with those members whose chat is still there.
    pub fn new(agent: &'a Subagent, is_there: impl Fn(&str) -> bool) -> Option<Self> {
        let workflow = agent.workflow.as_ref()?;
        let progress = Progress::new(agent, None);
        let mut agents: Vec<&WorkflowAgent> = workflow
            .agents
            .iter()
            .filter(|member| {
                let chat = member.child_thread_id.as_ref();
                chat.is_none_or(|chat| is_there(chat.as_str()))
            })
            .collect();
        let mut titles: BTreeMap<u64, &str> = BTreeMap::new();
        for member in &agents {
            if let (Some(phase), Some(title)) = (member.phase_index, &member.phase_title) {
                titles.insert(phase, title);
            }
        }
        // The plan knows better, but it can lack a phase that has begun.
        titles.extend(
            workflow
                .phases
                .iter()
                .map(|phase| (phase.index, phase.title.as_str())),
        );
        agents.sort_by_key(|member| member.index);
        let mut phases: BTreeMap<u64, Vec<Member>> = BTreeMap::new();
        let mut loose = Vec::new();
        for agent in agents {
            let member = Member::new(agent, &progress);
            match agent.phase_index {
                Some(phase) => phases.entry(phase).or_default().push(member),
                None => loose.push(member),
            }
        }
        let phases = phases.into_iter().map(|(index, members)| Phase {
            index,
            title: titles.get(&index).map_or_else(
                || Cow::Owned(format!("Phase {}", index + 1)),
                |title| Cow::Borrowed(*title),
            ),
            members,
        });
        Some(Self {
            name: workflow.name.as_deref(),
            phases: phases.collect(),
            loose,
        })
    }

    pub fn members(&self) -> impl Iterator<Item = &Member<'a>> {
        let phases = self.phases.iter().flat_map(|phase| &phase.members);
        phases.chain(&self.loose)
    }

    /// Adds the rows below an open workflow. `after` adds what belongs below a member.
    pub fn show(
        &self,
        below: &Below<'a, '_>,
        rows: &mut Vec<Row>,
        mut after: impl FnMut(&Member<'a>, &mut Vec<Row>),
    ) {
        for phase in &self.phases {
            let key = format!("{}:phase:{}", below.key, phase.index);
            let open = below.toggled.get(&key).copied();
            let open = open.unwrap_or_else(|| phase.is_running());
            let (status, tone) = phase.standing();
            rows.push(Row {
                status,
                tone,
                timing: phase.timing(),
                ..Row::new(
                    key,
                    below.depth,
                    Kind::Phase {
                        open,
                        settled: phase.settled(),
                        members: phase.members.len(),
                    },
                    phase.title.clone().into_owned(),
                )
            });
            if open {
                for member in &phase.members {
                    rows.push(below.member(member));
                    after(member, rows);
                }
            }
        }
        for member in &self.loose {
            rows.push(below.member(member));
            after(member, rows);
        }
    }
}

impl Below<'_, '_> {
    fn member(&self, member: &Member) -> Row {
        let agent = member.agent;
        let cached = agent.cached == Some(true);
        let key = format!("{}:agent:{}", self.agent.id.as_str(), agent.index);
        let timing = timing(member.status, member.started, member.ended);
        Row {
            thread: member.chat().map(Into::into),
            account: Some(self.account.to_owned()),
            driver: self.driver.map(str::to_owned),
            status: label(member.status.as_str()),
            tone: tone(member.status.as_str()),
            // Its answer took no time in this run.
            timing: timing.filter(|_| !cached),
            cached,
            detail: (self.detail)(member),
            usage: usage(agent.tool_calls, agent.total_tokens),
            card: self.member_card(agent),
            ..Row::new(key, self.depth, Kind::Member, agent.label.clone())
        }
    }

    fn member_card(&self, agent: &WorkflowAgent) -> Card {
        let level = agent.effort.as_deref();
        self.around
            .member_card(self.account, agent.model.as_deref(), level)
    }
}
