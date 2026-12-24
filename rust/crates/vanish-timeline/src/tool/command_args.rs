//! Wrapper commands and shell flags (`work-log/commandArguments`).

use crate::re::Matches as _;

pub(super) const SHELL_PROGRAMS: [&str; 7] = ["sh", "bash", "zsh", "dash", "ash", "ksh", "fish"];

re!(
    FISH_LONG_OPTION_WITH_VALUE,
    r"^--(?:init-command|debug(?:-stack-frames|-output)?|profile(?:-startup)?|features)$"
);
re!(FISH_SHORT, r"(?s)^-[hilnNPv]*([cCdDopf])(.*)$");
re!(SHELL_FLAGS, r"^[-+][a-zA-Z]*$");

/// Where a shell invocation's script is: the word and the offset in it.
pub(super) fn shell_invocation(
    shell: &str,
    tokens: &[String],
    start: usize,
) -> Option<(usize, usize)> {
    let mut inline = false;
    let operand = |index: usize, inline: bool| inline.then_some((index, 0));
    let mut i = start;
    let mut stdin = false;
    while i < tokens.len() {
        let option = tokens[i].as_str();
        if option == "--" || option == "-" {
            return operand(i + 1, inline);
        }
        if !option.starts_with(['-', '+']) {
            return operand(i, inline);
        }
        if shell == "fish" {
            if option == "--command" {
                return Some((i + 1, 0));
            }
            if option.starts_with("--command=") {
                return Some((i, "--command=".len()));
            }
            let found = FISH_SHORT.as_ref().and_then(|r| r.captures(option));
            let letter = found.as_ref().map(|c| c.get(1).map_or("", |m| m.as_str()));
            let attached = found
                .as_ref()
                .and_then(|c| c.get(2))
                .map_or("", |m| m.as_str());
            if letter == Some("c") {
                return Some(if attached.is_empty() {
                    (i + 1, 0)
                } else {
                    (i, option.len() - attached.len())
                });
            }
            if (letter.is_some() && attached.is_empty()) || FISH_LONG_OPTION_WITH_VALUE.hits(option)
            {
                i += 1;
            }
            i += 1;
            continue;
        }
        if option.starts_with("--") {
            if option == "--command" {
                let skip = if tokens.get(i + 1).is_some_and(|t| t == "--") {
                    2
                } else {
                    1
                };
                return Some((i + skip, 0));
            }
            if (inline || stdin) && matches!(shell, "bash" | "sh" | "dash") {
                return None;
            }
            if option == "--rcfile"
                || option == "--init-file"
                || (shell == "zsh" && option == "--emulate")
            {
                i += 1;
            }
            i += 1;
            continue;
        }
        // zsh and ksh can attach an option name to -o.
        let attaches = shell == "zsh" || shell == "ksh";
        let flags = if attaches {
            option.split('o').next().unwrap_or_default()
        } else {
            option
        };
        if !SHELL_FLAGS.hits(flags) {
            i += 1;
            continue;
        }
        if flags.contains('c') && (shell == "zsh" || flags.starts_with('-')) {
            inline = true;
        }
        if flags.contains('s') {
            stdin = flags.starts_with('-');
        }
        i += if attaches {
            usize::from(option.len() == flags.len() + 1 && option.ends_with('o'))
        } else {
            flags.matches(['o', 'O']).count()
        };
        if shell == "zsh" && flags.contains('b') {
            return operand(i + 1, inline);
        }
        i += 1;
    }
    operand(tokens.len(), inline)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wrapper {
    Env,
    Sudo,
}

const ENV_VALUES: [&str; 6] = ["-a", "--argv0", "-C", "--chdir", "-u", "--unset"];
const SUDO_VALUES: [&str; 20] = [
    "-C",
    "--close-from",
    "-D",
    "--chdir",
    "-g",
    "--group",
    "-h",
    "--host",
    "-p",
    "--prompt",
    "-R",
    "--chroot",
    "-r",
    "--role",
    "-T",
    "--command-timeout",
    "-t",
    "--type",
    "-u",
    "--user",
];
const ENV_FLAGS: [&str; 7] = [
    "-",
    "-0",
    "--null",
    "-i",
    "--ignore-environment",
    "--debug",
    "-v",
];
const SUDO_FLAGS: [&str; 23] = [
    "-A",
    "--askpass",
    "-B",
    "--bell",
    "-b",
    "--background",
    "-E",
    "-H",
    "--set-home",
    "-i",
    "--login",
    "-k",
    "--reset-timestamp",
    "-N",
    "--no-update",
    "-n",
    "--non-interactive",
    "-P",
    "--preserve-groups",
    "-S",
    "--stdin",
    "-s",
    "--shell",
];

re!(
    ASSIGNMENTS_ONLY,
    r#"^\s*(?:[A-Za-z_][A-Za-z0-9_]*=(?:"[^"\\]*"|'[^'\\]*'|[^\s"'\\])*(?:\s+|$))+$"#
);

pub(super) enum WrapperOption {
    /// How many words the option takes.
    Skip(usize),
    /// The command line carried by `env -S`.
    Command(String),
}

fn split_string(value: Option<&str>, width: usize) -> Option<WrapperOption> {
    let value = value.filter(|v| !v.is_empty())?;
    Some(if ASSIGNMENTS_ONLY.hits(value) {
        WrapperOption::Skip(width)
    } else {
        WrapperOption::Command(value.to_owned())
    })
}

pub(super) fn wrapper_option(
    wrapper: Wrapper,
    token: &str,
    next: Option<&str>,
) -> Option<WrapperOption> {
    let env = wrapper == Wrapper::Env;
    let takes_value = |flag: &str| {
        if env {
            ENV_VALUES.contains(&flag)
        } else {
            SUDO_VALUES.contains(&flag)
        }
    };
    let is_flag = |flag: &str| {
        if env {
            ENV_FLAGS.contains(&flag)
        } else {
            SUDO_FLAGS.contains(&flag) || flag == "--preserve-env"
        }
    };
    if env {
        if token == "--split-string" {
            return split_string(next, 2);
        }
        if let Some(value) = token.strip_prefix("--split-string=") {
            return split_string(Some(value), 1);
        }
    }
    if is_flag(token) {
        return Some(WrapperOption::Skip(1));
    }
    if token.starts_with("--") {
        if token.contains('=') {
            return Some(WrapperOption::Skip(1));
        }
        return (takes_value(token) && next.is_some()).then_some(WrapperOption::Skip(2));
    }
    if token.chars().count() < 2 {
        return None;
    }
    for (at, letter) in token.char_indices().skip(1) {
        let flag = format!("-{letter}");
        let rest = &token[at + letter.len_utf8()..];
        if env && flag == "-S" {
            return if rest.is_empty() {
                split_string(next, 2)
            } else {
                split_string(Some(rest), 1)
            };
        }
        if takes_value(&flag) {
            return if !rest.is_empty() {
                Some(WrapperOption::Skip(1))
            } else {
                next.map(|_| WrapperOption::Skip(2))
            };
        }
        if !is_flag(&flag) {
            return None;
        }
    }
    Some(WrapperOption::Skip(1))
}

pub(super) enum Target {
    Word(usize),
    /// `command -v`: only a lookup.
    Lookup,
}

re!(COMMAND_FLAGS, r"^-[pvV]+$");
re!(EXEC_NAME, r"^-[cl]*a$");
re!(EXEC_FLAGS, r"^-[cl]+$|^-[cl]*a.+");

/// The word that `command`, `builtin` or `exec` runs.
pub(super) fn wrapper_target(
    wrapper: &str,
    tokens: &[String],
    start: usize,
    skip_redirections: &dyn Fn(usize) -> Option<usize>,
) -> Option<Target> {
    let mut lookup = false;
    let found = |index: usize, lookup: bool| {
        Some(if lookup {
            Target::Lookup
        } else {
            Target::Word(index)
        })
    };
    let mut index = start;
    while index < tokens.len() {
        index = skip_redirections(index)?;
        let option = tokens.get(index).map(String::as_str);
        let Some(option) = option.filter(|o| o.starts_with('-') && *o != "-") else {
            return found(index, lookup);
        };
        if option == "--" {
            return if lookup {
                Some(Target::Lookup)
            } else {
                skip_redirections(index + 1).map(Target::Word)
            };
        }
        match wrapper {
            "command" => {
                if !COMMAND_FLAGS.hits(option) {
                    return None;
                }
                lookup |= option.contains(['v', 'V']);
            }
            "exec" => {
                if EXEC_NAME.hits(option) {
                    index = skip_redirections(index + 1)?;
                } else if !EXEC_FLAGS.hits(option) {
                    return None;
                }
            }
            _ => return None,
        }
        index += 1;
    }
    lookup.then_some(Target::Lookup)
}

re!(
    TIMEOUT_OPTION,
    r"^(?:-(?:[fpv]+|[fpv]*[ks].+)|--(?:foreground|preserve-status|verbose)|--(?:kill-after|signal)=.+)$"
);
re!(
    TIME_OPTION,
    r"(?s)^(?:-(?:[ahlpqv]+|[ahlpqv]*[fo].+)|--(?:append|portability|quiet|verbose)|--(?:format|output)=.+)$"
);
re!(
    REDIRECTION,
    r"(?s)^((?:(?:[0-9]+|\*|\{[A-Za-z_][A-Za-z0-9_]*\})?(?:<<<|<<-|<<|<>|>>|>\||<&|>&|<|>))|&>>|&>)(.*)$"
);

/// A redirection operator and what is attached to it.
pub(super) fn redirection(token: &str) -> Option<(&str, &str)> {
    let found = REDIRECTION.as_ref()?.captures(token)?;
    Some((
        found.get(1)?.as_str(),
        found.get(2).map_or("", |m| m.as_str()),
    ))
}

re!(SCRIPT_COMMAND, r"^(?:-[adefkpqr]*c|--command)$");
re!(SCRIPT_ATTACHED, r"(?s)^-[adefkpqr]*c(.+)$");
re!(
    SCRIPT_FLAGS,
    r"^(?:-[adefkpqr]+|--(?:append|flush|force|quiet|return))$"
);
re!(
    PERL_TIMEOUT,
    r"^\s*alarm[\s(]+(shift|[0-9]+)\)?\s*;\s*exec\s+@ARGV[\s;]*$"
);
re!(NICE_VALUE, r"^[+-]?[0-9]+$");
re!(NICE_OPTION, r"^(?:(?:-n|--adjustment=)[+-]?|--?)[0-9]+$");
re!(TIME_VALUE, r"^(?:-[ahlpqv]*[fo]|--(?:format|output))$");
re!(ARCH_FLAG, r"^-(?:arm64|arm64e|i386|x86_64|c)$");
re!(TIMEOUT_VALUE, r"^(?:-[fpv]*[ks]|--(?:kill-after|signal))$");
re!(DURATION, r"^(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)[smhd]?$");

pub(super) enum Wrapped {
    Word(usize),
    Script(String),
}

fn script_wrapped(tokens: &[String], index: usize) -> Option<Wrapped> {
    let mut file = 0;
    for (i, token) in tokens.iter().enumerate().skip(index + 1) {
        if let Some(command) = token.strip_prefix("--command=") {
            return Some(Wrapped::Script(command.to_owned()));
        }
        if SCRIPT_COMMAND.hits(token) {
            return tokens.get(i + 1).cloned().map(Wrapped::Script);
        }
        if let Some(found) = SCRIPT_ATTACHED.as_ref().and_then(|r| r.captures(token)) {
            return found.get(1).map(|m| Wrapped::Script(m.as_str().to_owned()));
        }
        if SCRIPT_FLAGS.hits(token) {
            continue;
        }
        if token.starts_with('-') || redirection(token).is_some() {
            return None;
        }
        if file != 0 {
            return (file > index + 1).then_some(Wrapped::Word(i));
        }
        file = i;
    }
    None
}

/// What `nohup`, `timeout`, `nice` and the like go on to run.
pub(super) fn wrapped_command(wrapper: &str, tokens: &[String], index: usize) -> Option<Wrapped> {
    let at = |i: usize| tokens.get(i).map(String::as_str);
    let word = |i: usize| at(i).filter(|t| !t.is_empty()).map(|_| Wrapped::Word(i));
    match wrapper {
        "bundle" => (at(index + 1) == Some("exec") && at(index + 2).is_some())
            .then_some(Wrapped::Word(index + 2)),
        "nohup" => {
            let target = index + 1 + usize::from(at(index + 1) == Some("--"));
            at(target)
                .filter(|t| !t.is_empty() && !t.starts_with('-'))
                .map(|_| Wrapped::Word(target))
        }
        "nice" => {
            let mut target = index + 1;
            loop {
                let option = at(target);
                if option == Some("--") {
                    return word(target + 1);
                }
                let Some(option) = option.filter(|o| o.starts_with('-')) else {
                    return word(target);
                };
                if option == "-n" || option == "--adjustment" {
                    if !NICE_VALUE.hits(at(target + 1).unwrap_or_default()) {
                        return None;
                    }
                    target += 2;
                } else if NICE_OPTION.hits(option) {
                    target += 1;
                } else {
                    return None;
                }
            }
        }
        "time" | "gtime" => {
            let mut target = index + 1;
            loop {
                let option = at(target);
                if let Some((_, attached)) = option.and_then(redirection) {
                    target += if attached.is_empty() { 2 } else { 1 };
                    continue;
                }
                if option == Some("--") {
                    return word(target + 1);
                }
                let Some(option) = option.filter(|o| o.starts_with('-')) else {
                    return word(target);
                };
                if TIME_VALUE.hits(option) {
                    target += 2;
                } else if TIME_OPTION.hits(option) {
                    target += 1;
                } else {
                    return None;
                }
            }
        }
        "script" => script_wrapped(tokens, index),
        "perl" => {
            if at(index + 1) != Some("-e") {
                return None;
            }
            let found = PERL_TIMEOUT
                .as_ref()?
                .captures(at(index + 2).unwrap_or_default())?;
            let seconds = found.get(1)?.as_str();
            let target = index + if seconds == "shift" { 4 } else { 3 };
            at(target).map(|_| Wrapped::Word(target))
        }
        "arch" => {
            let mut target = index + 1;
            while let Some(option) = at(target).filter(|o| o.starts_with('-')) {
                target += 1;
                if option == "--" {
                    break;
                }
                if matches!(option, "-arch" | "-d" | "-e") {
                    target += 1;
                } else if !ARCH_FLAG.hits(option) {
                    return None;
                }
            }
            word(target)
        }
        "timeout" | "gtimeout" => {
            let mut target = index + 1;
            loop {
                let option = at(target);
                if option == Some("--") {
                    target += 1;
                    break;
                }
                let Some(option) = option.filter(|o| o.starts_with('-')) else {
                    break;
                };
                if TIMEOUT_VALUE.hits(option) {
                    target += 2;
                } else if TIMEOUT_OPTION.hits(option) {
                    target += 1;
                } else {
                    return None;
                }
            }
            (DURATION.hits(at(target).unwrap_or_default()) && at(target + 1).is_some())
                .then_some(Wrapped::Word(target + 1))
        }
        _ => None,
    }
}
