//! How a chat's new worktree is coming along, as a card can show it.

/// Lines of a script's output that are shown.
const TAIL: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StageId {
    CheckProject,
    Fetch,
    Checkout,
    Submodules,
    Script,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageState {
    Waiting,
    Running,
    Done,
    Skipped,
    Warning,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    pub id: StageId,
    pub state: StageState,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub percent: Option<u64>,
    pub detail: Option<String>,
    pub tail: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub name: String,
    pub command: String,
    pub terminal: String,
}

/// What the server knows about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    pub phase: Phase,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub branch: Option<String>,
    pub base: Option<String>,
    pub worktree: Option<String>,
    pub script: Option<Script>,
    pub stages: Vec<Stage>,
    pub error: Option<String>,
}

/// One line of the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub id: StageId,
    pub label: String,
    pub state: StageState,
    pub note: Option<String>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub output: Vec<String>,
}

impl Setup {
    /// Whether the agent had to begin without its script having worked.
    fn script_failed(&self) -> bool {
        self.stages
            .iter()
            .any(|stage| stage.state == StageState::Failed)
    }

    #[must_use]
    pub fn summary(&self) -> &'static str {
        match self.phase {
            Phase::Running => "Setting up worktree…",
            Phase::Done if self.script_failed() => "Worktree ready, setup script failed",
            Phase::Done => "Worktree ready",
            Phase::Failed => "Worktree setup failed",
            Phase::Cancelled => "Worktree setup cancelled",
        }
    }

    #[must_use]
    pub fn failed(&self) -> bool {
        self.phase == Phase::Failed || (self.phase == Phase::Done && self.script_failed())
    }

    /// It can be stopped, or its message sent in the project's folder instead. Not in the first
    /// moment: nothing has been made that could be taken back.
    #[must_use]
    pub fn begun(&self) -> bool {
        !self
            .stages
            .iter()
            .any(|stage| stage.id == StageId::CheckProject && stage.state == StageState::Running)
    }

    /// The terminal the script runs in, once it does.
    #[must_use]
    pub fn terminal(&self) -> Option<&str> {
        let started = self
            .stages
            .iter()
            .any(|stage| stage.id == StageId::Script && stage.state != StageState::Waiting);
        let script = self.script.as_ref()?;
        started.then_some(script.terminal.as_str())
    }

    #[must_use]
    pub fn steps(&self) -> Vec<Step> {
        self.stages.iter().map(|stage| self.step(stage)).collect()
    }

    fn step(&self, stage: &Stage) -> Step {
        let label = match stage.id {
            StageId::CheckProject => "Check project and base branch",
            StageId::Fetch => "Fetch base branch",
            StageId::Checkout => "Check out files",
            StageId::Submodules => "Init submodules",
            StageId::Script => self
                .script
                .as_ref()
                .map_or("Run setup script", |script| script.name.as_str()),
            StageId::Agent => "Start agent",
        };
        let note = match stage.state {
            StageState::Waiting => None,
            StageState::Skipped => Some(stage.detail.clone().unwrap_or_else(|| "skipped".into())),
            StageState::Running if stage.id == StageId::Checkout && stage.percent.is_some() => {
                stage.percent.map(|percent| format!("{percent}%"))
            }
            _ => stage.detail.clone(),
        };
        let writes = stage.id == StageId::Script
            && matches!(stage.state, StageState::Running | StageState::Failed);
        let timed = !matches!(stage.state, StageState::Waiting | StageState::Skipped);
        Step {
            id: stage.id,
            label: label.into(),
            state: stage.state,
            note,
            started_at: stage.started_at.filter(|_| timed),
            // A step that the end of the setup cut off ended with it.
            ended_at: stage.ended_at.or(self.ended_at),
            output: if writes {
                let from = stage.tail.len().saturating_sub(TAIL);
                stage.tail[from..].to_vec()
            } else {
                Vec::new()
            },
        }
    }

    /// What "Details" lists.
    #[must_use]
    pub fn facts(&self, project: Option<&str>) -> Vec<(&'static str, String)> {
        let project = project.filter(|_| !self.begun());
        [
            ("Project", project),
            ("Branch", self.branch.as_deref()),
            ("Base", self.base.as_deref()),
            ("Path", self.worktree.as_deref()),
            (
                "Setup",
                self.script.as_ref().map(|script| script.command.as_str()),
            ),
        ]
        .into_iter()
        .filter_map(|(label, value)| Some((label, value?.to_owned())))
        .collect()
    }

    /// Whether the card is still worth its room: it goes once the agent works without a
    /// problem, and with the next message at the latest.
    #[must_use]
    pub fn visible(&self, agent_works: bool, last_follow_up: Option<i64>) -> bool {
        if self.phase == Phase::Running {
            return true;
        }
        if let (Some(sent), Some(ended)) = (last_follow_up, self.ended_at)
            && ended <= sent
        {
            return false;
        }
        self.phase != Phase::Done || !agent_works || self.script_failed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(id: StageId, state: StageState) -> Stage {
        Stage {
            id,
            state,
            started_at: Some(1),
            ended_at: None,
            percent: None,
            detail: None,
            tail: Vec::new(),
        }
    }

    fn setup(phase: Phase, stages: Vec<Stage>) -> Setup {
        Setup {
            phase,
            started_at: 1,
            ended_at: (phase != Phase::Running).then_some(9),
            branch: Some("fix/login".into()),
            base: Some("main".into()),
            worktree: None,
            script: Some(Script {
                name: "Install".into(),
                command: "pnpm install".into(),
                terminal: "t1".into(),
            }),
            stages,
            error: None,
        }
    }

    #[test]
    fn steps_say_what_happens() {
        let checkout = Stage {
            percent: Some(40),
            ..stage(StageId::Checkout, StageState::Running)
        };
        let script = Stage {
            tail: (0..6).map(|n| n.to_string()).collect(),
            ..stage(StageId::Script, StageState::Running)
        };
        let run = setup(
            Phase::Running,
            vec![
                stage(StageId::Fetch, StageState::Skipped),
                checkout,
                script,
                stage(StageId::Agent, StageState::Waiting),
            ],
        );
        let steps = run.steps();
        assert_eq!(steps[0].note.as_deref(), Some("skipped"));
        assert_eq!(steps[0].started_at, None);
        assert_eq!(steps[1].note.as_deref(), Some("40%"));
        assert_eq!(steps[2].label, "Install");
        assert_eq!(steps[2].output, ["2", "3", "4", "5"]);
        assert_eq!(run.terminal(), Some("t1"));
        assert!(run.begun());
    }

    #[test]
    fn the_first_check_cannot_be_stopped() {
        let first = setup(
            Phase::Running,
            vec![
                stage(StageId::CheckProject, StageState::Running),
                stage(StageId::Script, StageState::Waiting),
            ],
        );
        assert!(!first.begun());
        assert_eq!(first.terminal(), None);
        assert_eq!(first.facts(Some("/p"))[0].0, "Project");
    }

    #[test]
    fn it_leaves_when_the_agent_works() {
        let fine = setup(Phase::Done, vec![stage(StageId::Agent, StageState::Done)]);
        assert!(fine.visible(false, None));
        assert!(!fine.visible(true, None));
        let script = setup(
            Phase::Done,
            vec![stage(StageId::Script, StageState::Failed)],
        );
        assert!(script.failed() && script.visible(true, None));
        assert_eq!(script.summary(), "Worktree ready, setup script failed");
        assert!(!script.visible(true, Some(20)));
        assert!(script.visible(true, Some(5)));
        let stopped = setup(Phase::Cancelled, Vec::new());
        assert!(!stopped.failed() && stopped.visible(true, None));
    }

    #[test]
    fn a_step_that_was_cut_off_ends_with_the_setup() {
        let cut = setup(
            Phase::Cancelled,
            vec![stage(StageId::Checkout, StageState::Running)],
        );
        assert_eq!(cut.steps()[0].ended_at, Some(9));
    }
}
