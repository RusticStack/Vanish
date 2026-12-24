//! The list of tasks an agent keeps while it works (`findLatestTaskList`).

use vanish_contracts::{
    OrchestrationV2PlanArtifactProposedPlanStatus as ListStatus,
    OrchestrationV2PlanStepStatus as StepStatus, OrchestrationV2RunStatus as RunStatus,
};

use crate::chat::{ChatData, Plan, Run};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Pending,
    Running,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub text: String,
    pub progress: Progress,
    /// How long a finished one took, in milliseconds.
    pub took: Option<u64>,
}

fn is_live(run: &Run) -> bool {
    matches!(
        run.status,
        RunStatus::Preparing
            | RunStatus::Queued
            | RunStatus::Starting
            | RunStatus::Running
            | RunStatus::Waiting
    )
}

/// The tasks of a chat's newest list; empty without one.
#[must_use]
pub fn tasks(data: &ChatData) -> Vec<Task> {
    let run = |id: Option<&str>| data.runs.get(id?);
    let lists = data.plans.values().filter_map(|plan| match &**plan {
        Plan::TodoList(list) if list.status != ListStatus::Superseded => Some(list),
        _ => None,
    });
    // Plans come in no order: the turn that wrote a list says how new it is.
    let Some(list) = lists.max_by_key(|list| {
        let by = run(list.run_id.as_ref().map(|id| id.as_str()));
        by.map(|run| run.ordinal)
    }) else {
        return Vec::new();
    };
    let reported = list.reported_by_run_id.as_ref();
    let reporter = run(reported.or(list.run_id.as_ref()).map(|id| id.as_str()));
    // A later turn can go on with a list; one that does not say so counts while any turn works.
    let works = reporter.is_none_or(|run| is_live(run))
        || (reported.is_none() && data.runs.values().any(|run| is_live(run)));
    list.steps
        .iter()
        .map(|step| Task {
            id: step.id.clone(),
            text: step.text.clone(),
            progress: match step.status {
                StepStatus::Completed => Progress::Done,
                StepStatus::Running if works => Progress::Running,
                _ => Progress::Pending,
            },
            took: step.duration_ms,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn seen(change: impl FnOnce(&mut Value)) -> Vec<(String, Progress)> {
        let recorded = include_str!("../../tests/fixtures/thread-projection.json");
        let mut projection: Value = serde_json::from_str(recorded).unwrap();
        projection["plans"].as_array_mut().unwrap().truncate(1);
        change(&mut projection);
        let data = ChatData::from_projection(serde_json::from_value(projection).unwrap());
        let tasks = tasks(&data).into_iter();
        tasks.map(|task| (task.text, task.progress)).collect()
    }

    #[test]
    fn a_step_works_only_while_a_turn_does() {
        let step = |projection: &mut Value, run: &str| {
            projection["plans"][0]["steps"] =
                json!([{ "id": "one", "text": "Test", "status": "running" }]);
            projection["runs"][0]["status"] = run.into();
        };
        let working = seen(|projection| step(projection, "running"));
        assert_eq!(working, [("Test".to_owned(), Progress::Running)]);
        let ended = seen(|projection| step(projection, "completed"));
        assert_eq!(ended, [("Test".to_owned(), Progress::Pending)]);
    }

    #[test]
    fn the_list_of_the_newest_turn_counts() {
        let list = |id: &str, run: &Value, status: &str| {
            json!({
                "id": id, "threadId": "chat", "runId": run, "nodeId": "node", "status": status,
                "kind": "todo_list",
                "steps": [{ "id": id, "text": id, "status": "completed" }],
            })
        };
        let found = seen(|projection| {
            let (first, last) = (
                projection["runs"][0]["id"].clone(),
                projection["runs"][1]["id"].clone(),
            );
            projection["plans"] = json!([
                list("newer", &last, "active"),
                list("older", &first, "active"),
                list("replaced", &last, "superseded"),
            ]);
        });
        assert_eq!(found, [("newer".to_owned(), Progress::Done)]);
        assert_eq!(seen(|projection| projection["plans"] = json!([])), []);
    }
}
