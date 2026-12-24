//! What follows the name of a command, read after the same table that writes its `--help`.

use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;

use super::Outcome;

const HELP_WIDTH: usize = 96;

pub(super) struct Command {
    /// All words of it: `thread start`.
    pub(super) name: &'static str,
    pub(super) about: &'static str,
    pub(super) words: &'static [Word],
    pub(super) options: &'static [Opt],
    pub(super) run: for<'a> fn(&'a Args) -> Pin<Box<dyn Future<Output = Outcome> + 'a>>,
}

pub(super) struct Word {
    name: &'static str,
    help: &'static str,
    required: bool,
}

pub(super) const fn word(name: &'static str, help: &'static str) -> Word {
    Word {
        name,
        help,
        required: true,
    }
}

pub(super) const fn maybe(name: &'static str, help: &'static str) -> Word {
    Word {
        name,
        help,
        required: false,
    }
}

pub(super) struct Opt {
    name: &'static str,
    /// What the help calls its value; a switch has none.
    value: Option<&'static str>,
    many: bool,
    help: &'static str,
}

pub(super) const fn switch(name: &'static str, help: &'static str) -> Opt {
    Opt {
        name,
        value: None,
        many: false,
        help,
    }
}

pub(super) const fn value(name: &'static str, value: &'static str, help: &'static str) -> Opt {
    Opt {
        name,
        value: Some(value),
        many: false,
        help,
    }
}

pub(super) const fn many(name: &'static str, value: &'static str, help: &'static str) -> Opt {
    Opt {
        name,
        value: Some(value),
        many: true,
        help,
    }
}

pub(super) const BASE_DIR: Opt = value(
    "base-dir",
    "FOLDER",
    "The data folder of the server (default: VANISH_HOME or ~/.vanish)",
);
pub(super) const JSON: Opt = switch("json", "Print JSON instead of text");

#[derive(Debug, Default)]
pub(super) struct Args {
    words: Vec<(&'static str, String)>,
    options: Vec<(&'static str, String)>,
}

impl Args {
    /// A word the command requires.
    pub(super) fn word(&self, name: &str) -> &str {
        self.maybe(name).unwrap_or_default()
    }

    pub(super) fn maybe(&self, name: &str) -> Option<&str> {
        let mut words = self.words.iter();
        words
            .find(|word| word.0 == name)
            .map(|word| word.1.as_str())
    }

    pub(super) fn value(&self, name: &str) -> Option<&str> {
        self.values(name).next()
    }

    pub(super) fn values(&self, name: &str) -> impl Iterator<Item = &str> {
        let given = self.options.iter().filter(move |option| option.0 == name);
        given.map(|option| option.1.as_str())
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.value(name).is_some()
    }

    pub(super) fn json(&self) -> bool {
        self.has("json")
    }
}

/// `None` when the help is asked for.
pub(super) fn read(
    command: &Command,
    given: impl IntoIterator<Item = String>,
) -> Result<Option<Args>, String> {
    let mut given = given.into_iter();
    let mut args = Args::default();
    let mut only_words = false;
    while let Some(text) = given.next() {
        if only_words || text == "-" || !text.starts_with('-') {
            let word = command
                .words
                .get(args.words.len())
                .ok_or_else(|| format!("Unexpected argument: {text}"))?;
            args.words.push((word.name, text));
            continue;
        }
        match text.as_str() {
            "--" => {
                only_words = true;
                continue;
            }
            "--help" | "-h" => return Ok(None),
            _ => {}
        }
        let (name, inline) = match text.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (text.as_str(), None),
        };
        let option = name
            .strip_prefix("--")
            .and_then(|name| command.options.iter().find(|option| option.name == name))
            .ok_or_else(|| format!("Unknown option: {name}"))?;
        if !option.many && args.has(option.name) {
            return Err(format!("{name} is given more than once."));
        }
        let value = match (option.value, inline) {
            (None, None) => String::new(),
            (None, Some(_)) => return Err(format!("{name} takes no value.")),
            (Some(_), inline) => inline
                .or_else(|| given.next())
                .ok_or_else(|| format!("{name} needs a value."))?,
        };
        args.options.push((option.name, value));
    }
    match command.words.get(args.words.len()) {
        Some(word) if word.required => Err(format!("<{}> is missing.", word.name)),
        _ => Ok(Some(args)),
    }
}

/// Lines of a name and what it means, the second column aligned and wrapped.
pub(super) fn columns<'a>(rows: impl IntoIterator<Item = (String, &'a str)>) -> String {
    let rows: Vec<_> = rows.into_iter().collect();
    let width = rows.iter().map(|row| row.0.len()).max().unwrap_or_default();
    let mut text = String::new();
    for (name, help) in rows {
        let mut line = format!("  {name:width$} ");
        for part in help.split(' ') {
            if line.len() + part.len() >= HELP_WIDTH && line.len() > width + 4 {
                let _ = writeln!(text, "{line}");
                line = " ".repeat(width + 3);
            }
            line.push(' ');
            line.push_str(part);
        }
        let _ = writeln!(text, "{line}");
    }
    text
}

pub(super) fn help(command: &Command) -> String {
    let mut text = format!("{}\n\nUsage:\n  vanish {}", command.about, command.name);
    for word in command.words {
        let _ = match word.required {
            true => write!(text, " <{}>", word.name),
            false => write!(text, " [{}]", word.name),
        };
    }
    text.push_str(" [options]\n");
    if !command.words.is_empty() {
        let words = command.words.iter();
        text.push_str("\nArguments:\n");
        text.push_str(&columns(
            words.map(|word| (word.name.to_owned(), word.help)),
        ));
    }
    let options = command.options.iter().map(|option| {
        let value = option.value.map(|value| format!(" {value}"));
        let name = format!("--{}{}", option.name, value.unwrap_or_default());
        (name, option.help)
    });
    text.push_str("\nOptions:\n");
    text.push_str(&columns(
        options.chain([("--help".to_owned(), "Show this help")]),
    ));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Command = Command {
        name: "thread start",
        about: "Start a thread.",
        words: &[word("project", "Where"), maybe("message", "What")],
        options: &[
            switch("wait", "Wait"),
            value("title", "TEXT", "Its title"),
            many("option", "ID=VALUE", "More"),
        ],
        run: |_| Box::pin(async { Ok(()) }),
    };

    fn given(words: &[&str]) -> Result<Option<Args>, String> {
        read(&START, words.iter().map(|word| (*word).to_owned()))
    }

    #[test]
    fn words_and_options_come_in_any_order() {
        let args = given(&[
            "--wait",
            ".",
            "--title=a=b",
            "-",
            "--option",
            "x=1",
            "--option=y=2",
        ]);
        let args = args.unwrap().unwrap();
        assert_eq!(
            (args.word("project"), args.maybe("message")),
            (".", Some("-"))
        );
        assert_eq!(args.value("title"), Some("a=b"));
        assert_eq!(args.values("option").collect::<Vec<_>>(), ["x=1", "y=2"]);
        assert!(args.has("wait") && !args.json());
        let dashed = given(&[".", "--", "--title"]).unwrap().unwrap();
        assert_eq!(dashed.maybe("message"), Some("--title"));
        assert!(given(&[".", "--help", "--nonsense"]).unwrap().is_none());
    }

    #[test]
    fn what_a_command_does_not_know_is_named() {
        for (words, error) in [
            (&[][..], "<project> is missing."),
            (&["a", "b", "c"], "Unexpected argument: c"),
            (&["a", "--json"], "Unknown option: --json"),
            (&["a", "-x"], "Unknown option: -x"),
            (&["a", "--title"], "--title needs a value."),
            (&["a", "--wait=1"], "--wait takes no value."),
            (
                &["a", "--wait", "--wait"],
                "--wait is given more than once.",
            ),
        ] {
            assert_eq!(given(words).unwrap_err(), error);
        }
    }

    #[test]
    fn the_help_names_everything_in_lines_that_fit() {
        let text = help(&START);
        assert!(
            text.contains("vanish thread start <project> [message] [options]"),
            "{text}"
        );
        assert!(text.contains("  --option ID=VALUE  More\n"), "{text}");
        assert!(
            text.contains("  --help             Show this help\n"),
            "{text}"
        );
        let long = columns([("a".to_owned(), "word ".repeat(40).trim_end())]);
        assert!(long.lines().all(|line| line.len() <= HELP_WIDTH), "{long}");
        assert!(
            long.lines()
                .skip(1)
                .all(|line| line.starts_with("     word")),
            "{long}"
        );
    }
}
