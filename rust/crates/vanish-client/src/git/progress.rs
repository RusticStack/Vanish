//! What a running Git action says, and what it says when it is through.

use super::actions::ActionKind;

/// How long "Pushed ..." stays in the place of the button.
pub const DONE_FOR_MS: u64 = 10_000;
const SUBJECT_MAX: usize = 72;

/// A message of the action's stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    Phase { label: String },
    HookStarted { name: String },
    HookOutput { text: String },
    HookFinished,
}

/// A Git command that runs in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub text: String,
    /// The last line a hook wrote.
    pub output: Option<String>,
    /// Epoch milliseconds: since when it is at this step.
    pub since: i64,
    /// The step the hook interrupts, and since when.
    step: (String, i64),
    pub cancellable: bool,
}

impl Running {
    #[must_use]
    pub fn new(kind: ActionKind, now: i64) -> Self {
        let text = match kind {
            ActionKind::Pull => "Pulling latest changes...",
            _ => "Starting source control action...",
        };
        Self {
            text: text.into(),
            output: None,
            since: now,
            step: (text.into(), now),
            // A commit that is stopped halfway leaves the index in doubt.
            cancellable: matches!(kind, ActionKind::Push | ActionKind::CommitPush),
        }
    }

    pub fn apply(&mut self, progress: Progress, now: i64) {
        match progress {
            Progress::Phase { label } => {
                self.text.clone_from(&label);
                self.output = None;
                self.since = now;
                self.step = (label, now);
            }
            Progress::HookStarted { name } => {
                self.text = format!("Running {name}...");
                self.output = None;
                self.since = now;
            }
            Progress::HookOutput { text } => {
                if let Some(line) = text.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
                    self.output = Some(line.into());
                }
            }
            Progress::HookFinished => {
                self.text.clone_from(&self.step.0);
                self.since = self.step.1;
                self.output = None;
            }
        }
    }
}

/// What stands in the place of the button after it worked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub title: String,
    pub description: Option<String>,
}

#[must_use]
pub fn done(title: &str, description: Option<&str>) -> Done {
    let description = description.map(str::trim).filter(|text| !text.is_empty());
    Done {
        title: if title.trim().is_empty() {
            "Done".into()
        } else {
            title.trim().into()
        },
        description: description.map(|text| {
            // The server's own sentence about the index is not a commit's subject.
            if text.chars().count() <= SUBJECT_MAX || text.starts_with("Git could not") {
                return text.to_owned();
            }
            let cut: String = text.chars().take(SUBJECT_MAX - 1).collect();
            format!("{}…", cut.trim_end())
        }),
    }
}

#[must_use]
pub fn pulled(changed: bool, branch: &str, upstream: Option<&str>) -> Done {
    if changed {
        Done {
            title: "Pulled".into(),
            description: Some(format!(
                "Updated {branch} from {}",
                upstream.unwrap_or("upstream")
            )),
        }
    } else {
        Done {
            title: "Already up to date".into(),
            description: Some(format!("{branch} is already synchronized.")),
        }
    }
}

/// A failure without the words about the call that only a log needs: the server names the
/// operation and the folder in front of what Git said.
#[must_use]
pub fn said(text: &str) -> &str {
    let rest = if text.starts_with("Git command failed in ") {
        text.split_once("): ")
    } else if text.starts_with("Git manager failed in ")
        || text.starts_with("Text generation failed in ")
    {
        text.split_once(": ")
    } else {
        None
    };
    match rest {
        Some((_, rest)) if !rest.trim().is_empty() => said(rest.trim()),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hook_interrupts_the_step_it_belongs_to() {
        let mut run = Running::new(ActionKind::CommitPush, 10);
        assert!(run.cancellable);
        assert_eq!(run.text, "Starting source control action...");
        run.apply(
            Progress::Phase {
                label: "Committing...".into(),
            },
            20,
        );
        run.apply(
            Progress::HookStarted {
                name: "pre-commit".into(),
            },
            30,
        );
        run.apply(
            Progress::HookOutput {
                text: "one\ntwo\n\n".into(),
            },
            40,
        );
        assert_eq!(
            (run.text.as_str(), run.since),
            ("Running pre-commit...", 30)
        );
        assert_eq!(run.output.as_deref(), Some("two"));
        run.apply(
            Progress::HookOutput {
                text: "  \n".into(),
            },
            41,
        );
        assert_eq!(run.output.as_deref(), Some("two"));
        run.apply(Progress::HookFinished, 50);
        assert_eq!((run.text.as_str(), run.since), ("Committing...", 20));
        assert_eq!(run.output, None);
    }

    #[test]
    fn only_what_can_be_stopped_offers_it() {
        assert!(!Running::new(ActionKind::Commit, 0).cancellable);
        assert!(!Running::new(ActionKind::Pull, 0).cancellable);
        assert!(Running::new(ActionKind::Push, 0).cancellable);
    }

    #[test]
    fn a_long_subject_is_cut() {
        let long = "word ".repeat(30);
        let text = done("Committed 3f9c2ab", Some(&long)).description.unwrap();
        assert!(text.chars().count() <= SUBJECT_MAX && text.ends_with('…'));
        assert_eq!(done(" ", None).title, "Done");
        assert_eq!(done("Pushed", Some(" ")).description, None);
    }

    #[test]
    fn a_failure_is_said_without_the_call() {
        let git = "Git command failed in GitVcsDriver.push (C:/work (old)/api): git push failed (remote_unreachable)";
        assert_eq!(said(git), "git push failed (remote_unreachable)");
        let manager = "Git manager failed in runStackedAction: Nothing to commit: all is clean";
        assert_eq!(said(manager), "Nothing to commit: all is clean");
        let text = "Text generation failed in generateCommitMessage: Only Claude Code and Codex can write a commit message.";
        assert_eq!(
            said(text),
            "Only Claude Code and Codex can write a commit message."
        );
        assert_eq!(said("Branch main is gone."), "Branch main is gone.");
    }

    #[test]
    fn a_pull_without_a_known_upstream_says_so() {
        let done = pulled(true, "main", None);
        assert_eq!(done.description.unwrap(), "Updated main from upstream");
    }
}
