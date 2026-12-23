//! The phases and agents of a running workflow, as its `task_*` messages report them. Replaces
//! `claudeWorkflowProgress.ts`.

use std::collections::BTreeMap;

use serde_json::Value;

/// `task_type` of a workflow task.
pub(crate) const TASK_TYPE: &str = "local_workflow";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Workflow {
    pub name: Option<String>,
    pub run_handles: Option<RunHandles>,
    pub phases: Vec<Phase>,
    pub agents: Vec<Agent>,
    pub total_tokens: Option<u64>,
    pub tool_calls: Option<u64>,
    pub duration_ms: Option<u64>,
}

/// Where a run keeps its files; only the launch's result carries them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunHandles {
    pub run_id: Option<String>,
    pub transcript_dir: Option<String>,
    pub script_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phase {
    pub index: u64,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState {
    Queued,
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub index: u64,
    pub label: String,
    pub state: AgentState,
    /// Failed only because the run was stopped.
    pub stopped: bool,
    pub cached: bool,
    pub agent_id: Option<String>,
    pub phase_index: Option<u64>,
    pub phase_title: Option<String>,
    pub model: Option<String>,
    pub attempt: Option<u64>,
    pub total_tokens: Option<u64>,
    pub tool_calls: Option<u64>,
    pub duration_ms: Option<u64>,
    /// Milliseconds since the Unix epoch, as are the two below.
    pub queued_at: Option<u64>,
    pub started_at: Option<u64>,
    pub completed_at: Option<u64>,
    pub prompt: Option<String>,
    pub result: Option<String>,
}

impl Agent {
    /// `newer`'s values, else these.
    fn updated_by(&self, newer: &Self) -> Self {
        let text = |a: &Option<String>, b: &Option<String>| b.clone().or_else(|| a.clone());
        Self {
            index: newer.index,
            label: newer.label.clone(),
            state: newer.state,
            stopped: newer.stopped,
            cached: newer.cached || self.cached,
            agent_id: text(&self.agent_id, &newer.agent_id),
            phase_index: newer.phase_index.or(self.phase_index),
            phase_title: text(&self.phase_title, &newer.phase_title),
            model: text(&self.model, &newer.model),
            attempt: newer.attempt.or(self.attempt),
            total_tokens: newer.total_tokens.or(self.total_tokens),
            tool_calls: newer.tool_calls.or(self.tool_calls),
            duration_ms: newer.duration_ms.or(self.duration_ms),
            queued_at: newer.queued_at.or(self.queued_at),
            started_at: newer.started_at.or(self.started_at),
            completed_at: newer.completed_at.or(self.completed_at),
            prompt: text(&self.prompt, &newer.prompt),
            result: text(&self.result, &newer.result),
        }
    }
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

fn preview(value: &Value) -> Option<String> {
    value.as_str().filter(|t| !t.is_empty()).map(str::to_owned)
}

fn phase(entry: &Value) -> Option<Phase> {
    Some(Phase {
        index: entry["index"].as_u64()?,
        title: text(&entry["title"])?,
    })
}

fn agent(entry: &Value) -> Option<Agent> {
    let index = entry["index"].as_u64()?;
    let label = text(&entry["label"])?;
    let started_at = entry["startedAt"].as_u64();
    let state = match text(&entry["state"]).as_deref() {
        Some("queued") => AgentState::Queued,
        // Claude marks members `start` when scheduled; they only run once a slot is free.
        Some("start") if started_at.is_none() => AgentState::Queued,
        Some("done") => AgentState::Completed,
        Some("error") => AgentState::Failed,
        _ => AgentState::Running,
    };
    let ended = matches!(state, AgentState::Completed | AgentState::Failed);
    Some(Agent {
        index,
        label,
        state,
        stopped: state == AgentState::Failed && entry["endedWithRun"] == "stopped",
        cached: entry["cached"] == true,
        agent_id: text(&entry["agentId"]),
        phase_index: entry["phaseIndex"].as_u64(),
        phase_title: text(&entry["phaseTitle"]),
        model: text(&entry["model"]),
        attempt: entry["attempt"].as_u64(),
        total_tokens: entry["tokens"].as_u64(),
        tool_calls: entry["toolCalls"].as_u64(),
        duration_ms: entry["durationMs"].as_u64(),
        queued_at: entry["queuedAt"].as_u64(),
        started_at,
        // The last progress tick is the nearest end instant Claude reports.
        completed_at: entry["lastProgressAt"].as_u64().filter(|_| ended),
        prompt: preview(&entry["promptPreview"]),
        result: preview(&entry["resultPreview"]),
    })
}

/// The handles in the result of a workflow's launch.
pub(crate) fn run_handles(tool_use_result: &Value) -> Option<RunHandles> {
    if text(&tool_use_result["taskType"]).as_deref() != Some(TASK_TYPE) {
        return None;
    }
    let handles = RunHandles {
        run_id: text(&tool_use_result["runId"]),
        transcript_dir: text(&tool_use_result["transcriptDir"]),
        script_path: text(&tool_use_result["scriptPath"]),
    };
    (handles != RunHandles::default()).then_some(handles)
}

fn merge_agent(prior: Option<&Agent>, next: &Agent) -> Option<Agent> {
    let Some(prior) = prior else {
        return Some(next.clone());
    };
    let attempt = |a: &Agent| a.attempt.unwrap_or(1);
    let next_attempt = next.attempt.unwrap_or_else(|| attempt(prior));
    if next_attempt < attempt(prior) {
        return None;
    }
    let restarted = next_attempt > attempt(prior);
    let ended = matches!(prior.state, AgentState::Completed | AgentState::Failed);
    let regressed = !restarted
        && ((ended && next.state != prior.state)
            || (prior.state == AgentState::Running && next.state == AgentState::Queued));
    let mut merged = if regressed {
        next.updated_by(prior)
    } else if restarted {
        // A new attempt keeps only where it belongs.
        let mut merged = next.clone();
        merged.phase_index = merged.phase_index.or(prior.phase_index);
        merged.phase_title = merged.phase_title.or_else(|| prior.phase_title.clone());
        merged
    } else {
        prior.updated_by(next)
    };
    merged.stopped =
        merged.state == AgentState::Failed && (next.stopped || (!restarted && prior.stopped));
    Some(merged)
}

/// Folds one `task_started`, `task_progress` or `task_notification` message, or a launch's
/// result, into `previous`. `None` when nothing says this task is a workflow.
pub(crate) fn merge(
    previous: Option<&Workflow>,
    name: Option<String>,
    handles: Option<RunHandles>,
    message: &Value,
) -> Option<Workflow> {
    let entries = message["workflow_progress"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let kind = |entry: &Value, want: &str| text(&entry["type"]).as_deref() == Some(want);
    let phases: Vec<Phase> = entries
        .iter()
        .filter(|e| kind(e, "workflow_phase"))
        .filter_map(phase)
        .collect();
    let agents: Vec<Agent> = entries
        .iter()
        .filter(|e| kind(e, "workflow_agent"))
        .filter_map(agent)
        .collect();
    if previous.is_none()
        && name.is_none()
        && handles.is_none()
        && phases.is_empty()
        && agents.is_empty()
    {
        return None;
    }
    let mut workflow = previous.cloned().unwrap_or_default();
    let mut by_index: BTreeMap<u64, Phase> =
        workflow.phases.drain(..).map(|p| (p.index, p)).collect();
    by_index.extend(phases.into_iter().map(|p| (p.index, p)));
    workflow.phases = by_index.into_values().collect();
    let mut by_index: BTreeMap<u64, Agent> =
        workflow.agents.drain(..).map(|a| (a.index, a)).collect();
    for next in &agents {
        if let Some(merged) = merge_agent(by_index.get(&next.index), next) {
            by_index.insert(next.index, merged);
        }
    }
    workflow.agents = by_index.into_values().collect();
    workflow.name = name.or(workflow.name);
    if let Some(handles) = handles {
        let old = workflow.run_handles.take().unwrap_or_default();
        workflow.run_handles = Some(RunHandles {
            run_id: handles.run_id.or(old.run_id),
            transcript_dir: handles.transcript_dir.or(old.transcript_dir),
            script_path: handles.script_path.or(old.script_path),
        });
    }
    let usage = &message["usage"];
    workflow.total_tokens = usage["total_tokens"].as_u64().or(workflow.total_tokens);
    workflow.tool_calls = usage["tool_uses"].as_u64().or(workflow.tool_calls);
    workflow.duration_ms = usage["duration_ms"].as_u64().or(workflow.duration_ms);
    Some(workflow)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn frame(entries: &[Value]) -> Value {
        json!({ "workflow_progress": entries })
    }

    fn member(overrides: Value) -> Value {
        let mut entry = json!({
            "type": "workflow_agent", "index": 1, "label": "alpha:one", "state": "start",
            "phaseIndex": 1, "phaseTitle": "Alpha",
        });
        if let (Some(entry), Value::Object(overrides)) = (entry.as_object_mut(), overrides) {
            entry.extend(overrides);
        }
        entry
    }

    #[test]
    fn maps_states_and_keeps_the_roster_through_a_usage_only_frame() {
        let first = merge(
            None,
            Some("probe".to_owned()),
            None,
            &frame(&[
                json!({ "type": "workflow_phase", "index": 1, "title": "Alpha" }),
                member(json!({ "state": "done", "startedAt": 10, "lastProgressAt": 20 })),
                member(json!({ "index": 2, "state": "queued", "lastProgressAt": 1000 })),
                member(json!({ "index": 3, "state": "progress" })),
            ]),
        )
        .expect("a workflow");
        let states: Vec<_> = first
            .agents
            .iter()
            .map(|a| (a.state, a.completed_at))
            .collect();
        assert_eq!(
            states,
            [
                (AgentState::Completed, Some(20)),
                (AgentState::Queued, None),
                (AgentState::Running, None),
            ]
        );
        let usage = json!({ "usage": { "total_tokens": 250, "tool_uses": 2, "duration_ms": 900 } });
        let second = merge(Some(&first), None, None, &usage).expect("a workflow");
        assert_eq!(second.agents, first.agents);
        assert_eq!(second.name.as_deref(), Some("probe"));
        assert_eq!(second.total_tokens, Some(250));
    }

    #[test]
    fn a_late_frame_neither_regresses_a_member_nor_stops_it() {
        let done = member(json!({ "state": "done", "attempt": 2, "resultPreview": "new" }));
        let first = merge(None, None, None, &frame(&[done])).expect("a workflow");
        let stale = member(json!({ "state": "queued", "attempt": 2, "resultPreview": "old" }));
        let second = merge(Some(&first), None, None, &frame(&[stale])).expect("a workflow");
        assert_eq!(second.agents, first.agents);

        let failed = member(json!({ "state": "error", "endedWithRun": "stopped", "attempt": 3 }));
        let third = merge(Some(&second), None, None, &frame(&[failed])).expect("a workflow");
        assert!(third.agents[0].stopped);
        let again = member(json!({ "attempt": 4, "startedAt": 5 }));
        let fourth = merge(Some(&third), None, None, &frame(&[again])).expect("a workflow");
        assert_eq!(
            (fourth.agents[0].state, fourth.agents[0].stopped),
            (AgentState::Running, false)
        );
        assert_eq!(fourth.agents[0].result, None);
    }
}
