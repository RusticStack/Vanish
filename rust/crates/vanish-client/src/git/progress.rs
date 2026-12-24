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

/// A Git failure in a line or two: what it is about, and the reason the server found.
#[must_use]
pub fn failure(detail: &str, reason: Option<&str>) -> String {
    let detail = if detail.trim().is_empty() {
        "An error occurred."
    } else {
        detail.trim()
    };
    match reason {
        Some(reason) => format!("{detail} ({reason})"),
        None => detail.into(),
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
    fn failures_name_their_reason() {
        assert_eq!(
            failure("git push failed", Some("remote_unreachable")),
            "git push failed (remote_unreachable)"
        );
        assert_eq!(failure(" ", None), "An error occurred.");
        assert_eq!(
            pulled(true, "main", None).description.unwrap(),
            "Updated main from upstream"
        );
    }
}
