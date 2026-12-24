//! The commands a person or a script types. They ask the running server; only `doctor` and
//! `environment name` also work while none runs.

mod app;
mod args;
mod browser;
mod doctor;
mod environment;
mod folders;
mod link;
mod project;
mod service;
mod thread;
mod tools;
mod usage;
mod wait;
mod workflow;

use std::fmt::Display;
use std::io::Write as _;
use std::process::ExitCode;

use args::Command;
use serde::Serialize;

pub(crate) use app::is_folder;
#[cfg(target_os = "linux")]
pub(crate) use browser::script as browser_script;

/// A run waits for a person: a script can tell it from a failed one.
const NEEDS_ANSWER: u8 = 2;

const GROUPS: [Row; 7] = [
    ("thread", "Start, message and read threads"),
    ("project", "List, add, rename and remove projects"),
    ("workflow", "Start, inspect and steer durable workflow runs"),
    (
        "usage",
        "Read token use, its price and the limits of subscriptions as JSON",
    ),
    ("environment", "Name this computer on every device"),
    ("browser", "Open pages in Vanish's browser"),
    ("service", "Start the server with this computer"),
];
const ALL: [&[Command]; 9] = [
    thread::COMMANDS,
    project::COMMANDS,
    workflow::COMMANDS,
    usage::COMMANDS,
    environment::COMMANDS,
    browser::COMMANDS,
    service::COMMANDS,
    doctor::COMMANDS,
    app::COMMANDS,
];

/// Why a command ends without having done its work.
#[derive(Debug)]
struct Failure {
    says: String,
    code: u8,
}

type Outcome = Result<(), Failure>;

impl Failure {
    fn new(says: impl Into<String>) -> Self {
        Self {
            says: says.into(),
            code: 1,
        }
    }
}

// Whoever reads the output may be gone, as with `vanish thread list | head`.
fn say(text: impl Display) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

/// Beside the result, so that what `--json` prints stays alone.
fn note(text: impl Display) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

fn say_json(value: &impl Serialize) -> Outcome {
    let text = serde_json::to_string(value).map_err(|error| Failure::new(error.to_string()))?;
    say(text);
    Ok(())
}

fn commands() -> impl Iterator<Item = &'static Command> {
    ALL.into_iter().flatten()
}

/// A command and what it does.
type Row = (&'static str, &'static str);

/// The commands in the help of the whole program, with those it has itself.
pub(crate) fn overview(before: &[Row], after: &[Row]) -> String {
    let single = commands().filter(|command| !command.name.contains(' '));
    let own = GROUPS
        .into_iter()
        .chain(single.map(|command| (command.name, command.about)));
    let rows = before
        .iter()
        .copied()
        .chain(own)
        .chain(after.iter().copied());
    args::columns(rows.map(|(name, about)| (format!("vanish {name}"), about)))
}

fn help_of(group: &str, about: &str) -> String {
    let members = commands().filter(|command| belongs(command, group));
    let rows = members.map(|command| (format!("vanish {}", command.name), command.about));
    format!(
        "{about}\n\n{}\nvanish {group} COMMAND --help shows the options of one.\n",
        args::columns(rows)
    )
}

fn belongs(command: &Command, group: &str) -> bool {
    command.name.split(' ').next() == Some(group)
}

/// Runs the command that begins with `first`, or gives nothing when there is none.
pub(crate) fn run(first: &str, rest: Vec<String>) -> Option<ExitCode> {
    let mut rest = rest.into_iter().peekable();
    let command = match GROUPS.iter().find(|(group, _)| *group == first) {
        None => commands().find(|command| command.name == first)?,
        Some((group, about)) => {
            let word = rest.next_if(|word| !word.starts_with('-'));
            let named = word.as_ref().map(|word| format!("{group} {word}"));
            match commands().find(|command| Some(command.name) == named.as_deref()) {
                Some(command) => command,
                None if word.is_none() => {
                    let _ = write!(std::io::stdout(), "{}", help_of(group, about));
                    return Some(ExitCode::SUCCESS);
                }
                None => {
                    note(format!("Unknown command: {}\n", named.unwrap_or_default()));
                    let _ = write!(std::io::stderr(), "{}", help_of(group, about));
                    return Some(ExitCode::FAILURE);
                }
            }
        }
    };
    let args = match args::read(command, rest) {
        Ok(Some(args)) => args,
        Ok(None) => {
            let _ = write!(std::io::stdout(), "{}", args::help(command));
            return Some(ExitCode::SUCCESS);
        }
        Err(error) => {
            note(format!(
                "{error}\nvanish {} --help shows what it takes.",
                command.name
            ));
            return Some(ExitCode::FAILURE);
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let done = runtime
        .map_err(|error| Failure::new(error.to_string()))
        .and_then(|runtime| runtime.block_on((command.run)(&args)));
    Some(match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            note(failure.says);
            ExitCode::from(failure.code)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_has_commands_and_every_command_is_found() {
        for (group, _) in GROUPS {
            assert!(commands().any(|command| belongs(command, group)), "{group}");
        }
        for command in commands() {
            let first = command.name.split(' ').next().unwrap();
            let grouped = GROUPS.iter().any(|(group, _)| *group == first);
            assert_eq!(command.name.contains(' '), grouped, "{}", command.name);
        }
        assert!(run("serve", Vec::new()).is_none());
        let text = overview(&[("FOLDER", "Open it")], &[]);
        for name in ["vanish thread ", "vanish doctor ", "vanish app "] {
            assert!(text.contains(name), "{name} in {text}");
        }
        assert!(!text.contains("vanish thread start"));
        assert!(help_of("thread", "About").contains("vanish thread start"));
    }
}
