//! Reads a shell command line for its display text and the program it runs.

use std::collections::HashMap;

use super::command_args::{
    SHELL_PROGRAMS, Target, Wrapped, Wrapper, WrapperOption, redirection, shell_invocation,
    wrapped_command, wrapper_option, wrapper_target,
};
use crate::re::Matches as _;

const MAX_COMMAND_SEGMENTS: usize = 64;

const WINDOWS_SHELL_PROGRAMS: [&str; 6] = [
    "cmd",
    "cmd.exe",
    "powershell",
    "powershell.exe",
    "pwsh",
    "pwsh.exe",
];
const SHELL_PRECOMMAND_MODIFIERS: [&str; 3] = ["nocorrect", "noglob", "time"];
const POWERSHELL_SETUP_PROGRAMS: [&str; 3] = ["pop-location", "push-location", "set-location"];
/// Name, shortest prefix, exact aliases.
const POWERSHELL_PARAMETERS: [(&str, &str, &[&str]); 18] = [
    ("command", "c", &[]),
    ("configurationname", "config", &[]),
    ("configurationfile", "configurationfile", &[]),
    ("custompipename", "custompipename", &[]),
    ("encodedcommand", "e", &["ec"]),
    ("executionpolicy", "ex", &["ep"]),
    ("file", "f", &[]),
    ("inputformat", "inp", &["if"]),
    ("mta", "mta", &[]),
    ("nologo", "nol", &[]),
    ("noninteractive", "noni", &[]),
    ("noprofile", "nop", &[]),
    ("outputformat", "o", &["of"]),
    ("settingsfile", "settingsfile", &["settings"]),
    ("sta", "sta", &[]),
    ("version", "v", &[]),
    ("windowstyle", "w", &[]),
    ("workingdirectory", "wo", &["wd"]),
];
const POWERSHELL_FLAGS: [&str; 5] = ["mta", "nologo", "noninteractive", "noprofile", "sta"];
const POWERSHELL_OPTIONS_WITH_VALUE: [&str; 10] = [
    "configurationfile",
    "configurationname",
    "custompipename",
    "executionpolicy",
    "inputformat",
    "outputformat",
    "settingsfile",
    "version",
    "windowstyle",
    "workingdirectory",
];
const START_PROCESS_FLAGS: [&str; 9] = [
    "-confirm",
    "-debug",
    "-loaduserprofile",
    "-nonewwindow",
    "-passthru",
    "-usenewenvironment",
    "-verbose",
    "-wait",
    "-whatif",
];
const START_PROCESS_OPTIONS_WITH_VALUE: [&str; 19] = [
    "-argumentlist",
    "-credential",
    "-environment",
    "-erroraction",
    "-errorvariable",
    "-informationaction",
    "-informationvariable",
    "-outbuffer",
    "-outvariable",
    "-pipelinevariable",
    "-progressaction",
    "-redirectstandarderror",
    "-redirectstandardinput",
    "-redirectstandardoutput",
    "-verb",
    "-warningaction",
    "-warningvariable",
    "-windowstyle",
    "-workingdirectory",
];
const SKIPPABLE_SUDO_PROBES: [&str; 4] = ["[", "[[", "test", "true"];
const NON_PROGRAM_PREFIX: &str = "<>(){}[];|&$`#!%@:";
const NON_PROGRAM_SUFFIX: &str = "){]}`";
const LEAD_IN_PROGRAMS: [&str; 7] = [
    "date",
    "echo",
    "mkdir",
    "printf",
    "pwd",
    "write-host",
    "write-output",
];
const NON_DESCRIPTIVE: &str = "! # . : [ [[ alias and autoload begin bg bind bindkey break builtin caller case catch cd command compgen complete compopt continue coproc declare dirs disown do done elif else enable end esac eval exec exit export false fc fg fi finally for foreach function getopts history if in jobs let local logout mapfile nocorrect noglob not or popd pushd read readarray readonly repeat return select set setopt shift shopt source switch suspend test then time times trap try true type typeset ulimit umask unalias until unset unsetopt wait while";
const TERMINAL_PROGRAMS: &str = "and begin break case catch continue coproc do done elif else end esac exec exit false fi finally for foreach function if in not or repeat return select switch then try until while";

fn listed(list: &str, word: &str) -> bool {
    list.split(' ').any(|entry| entry == word)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shell {
    Posix,
    Fish,
    Windows,
}

/// Which quoting rules the text being read follows.
#[derive(Debug, Clone, Copy, Default)]
struct Rules {
    posix_words: bool,
    payload: Option<Shell>,
}

impl Rules {
    fn separates(self, c: char) -> bool {
        if self.posix_words {
            matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ')
        } else {
            c.is_whitespace() || c == '\u{feff}'
        }
    }

    fn any_separator(self, text: &str) -> bool {
        text.chars().any(|c| self.separates(c))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Program {
    Name(String),
    /// Some command, not worth naming.
    Generic,
}

type Found = Option<Program>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    Exec,
    Shell,
}

fn text_of(chars: &[char]) -> String {
    chars.iter().collect()
}

fn at(chars: &[char], index: usize) -> Option<char> {
    chars.get(index).copied()
}

fn find_from(chars: &[char], wanted: char, from: usize) -> Option<usize> {
    chars
        .iter()
        .skip(from)
        .position(|&c| c == wanted)
        .map(|at| at + from)
}

fn power_shell_parameter(token: &str) -> Option<&'static str> {
    let key = token.strip_prefix('-')?.to_lowercase();
    POWERSHELL_PARAMETERS
        .iter()
        .find(|(name, shortest, aliases)| {
            aliases.contains(&key.as_str()) || key.len() >= shortest.len() && name.starts_with(&key)
        })
        .map(|(name, ..)| *name)
}

fn is_pwsh_version(shell: &str, parameter: Option<&str>) -> bool {
    parameter == Some("version") && shell.starts_with("pwsh")
}

re!(
    QUOTED_DEFAULT_PARAM,
    r"^(?:[A-Za-z_][A-Za-z0-9_]*(?:\[[^\]$\{]*\])?|[0-9]+|[*@#?$!-]):?[-=+?]"
);

fn quoted_param_frame(chars: &[char], brace: usize) -> &'static str {
    let head: String = chars.iter().skip(brace + 1).take(512).collect();
    if QUOTED_DEFAULT_PARAM.hits(&head) {
        "\"}"
    } else {
        "}"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quote {
    Double,
    Single,
    Ansi,
}

impl Quote {
    fn closer(self) -> char {
        match self {
            Self::Double => '"',
            Self::Single | Self::Ansi => '\'',
        }
    }
}

#[derive(Debug, Default)]
struct Syntax {
    /// Token index of each redirection, and whether it had quotes.
    redirections: HashMap<usize, bool>,
    token_ends: Vec<usize>,
    substitution: bool,
}

/// The last character of the quoted expansion starting at `start`.
#[allow(clippy::too_many_lines)]
fn quoted_expansion_end(
    rules: Rules,
    chars: &[char],
    start: usize,
    quote: Option<Quote>,
    mut syntax: Option<&mut Syntax>,
) -> usize {
    let open = (quote == Some(Quote::Double) && at(chars, start) == Some('$'))
        .then(|| at(chars, start + 1))
        .flatten();
    if open != Some('(') && open != Some('{') {
        return if open == Some('$') { start + 1 } else { start };
    }
    let mut stack: Vec<&'static str> = Vec::new();
    let mut opens: Vec<Option<usize>> = Vec::new();
    let mut heredoc_frames: Vec<Vec<Heredoc>> = Vec::new();
    // Whether each open arithmetic frame holds text a command would not.
    let mut arithmetic: Vec<bool> = Vec::new();
    let mut settled: HashMap<usize, usize> = HashMap::new();
    macro_rules! push {
        ($frame:expr, $at:expr) => {{
            let frame: &'static str = $frame;
            if frame == "$)" {
                if let Some(syntax) = syntax.as_deref_mut() {
                    syntax.substitution = true;
                }
            }
            stack.push(frame);
            opens.push($at);
            if frame == "$)" || frame == "w)" {
                heredoc_frames.push(Vec::new());
            }
        }};
    }
    macro_rules! push_arithmetic {
        ($at:expr) => {{
            push!("A)", Some($at));
            push!("a)", None);
            arithmetic.push(false);
        }};
    }
    if open == Some('(') && at(chars, start + 2) == Some('(') {
        push_arithmetic!(start);
    } else if open == Some('(') {
        push!("$)", None);
    } else {
        push!(quoted_param_frame(chars, start + 1), None);
    }
    let mut word_start = true;
    let mut i = start + stack.len() + 1;
    while i < chars.len() {
        let ch = chars[i];
        let top = stack.last().copied().unwrap_or_default();
        let in_command = matches!(top, "$)" | ")" | "w)");
        let in_arithmetic = matches!(top, "a)" | "A)");
        let allow_single = in_command || top == "}" || in_arithmetic;
        let pair = (ch == '$' && top != "'" && top != "$'")
            .then(|| at(chars, i + 1))
            .flatten();
        if in_arithmetic
            && (ch == '#' || ch == '<' && at(chars, i + 1) == Some('<'))
            && let Some(dirty) = arithmetic.last_mut()
        {
            *dirty = true;
        }
        if ch == '\\' && top != "'" || pair == Some('$') {
            i += 1;
        } else if top.ends_with(ch) {
            stack.pop();
            let opened = opens.pop().flatten();
            if top == "$)" || top == "w)" {
                heredoc_frames.pop();
            }
            if top == "A)" {
                arithmetic.pop();
            } else if let Some(opened) = opened {
                settled.insert(opened, i);
            }
            if top == "a)" && stack.last() == Some(&"A)") && at(chars, i + 1) != Some(')') {
                let opening = opens.last().copied().flatten().unwrap_or(start);
                let dollar = at(chars, opening) == Some('$');
                stack.pop();
                opens.pop();
                push!(if dollar { "$)" } else { ")" }, Some(opening));
                if arithmetic.pop() == Some(true) {
                    i = opening + usize::from(dollar);
                }
                word_start = true;
                i += 1;
                continue;
            }
        } else if matches!(pair, Some('(' | '{')) || pair == Some('\'') && allow_single {
            if let Some(&end) = settled.get(&i) {
                i = end + 1;
                word_start = false;
                continue;
            }
            if pair == Some('(') && at(chars, i + 2) == Some('(') {
                push_arithmetic!(i);
                i += 2;
            } else {
                let frame = match pair {
                    Some('(') => "$)",
                    Some('{') if top == "\"" || top == "\"}" => quoted_param_frame(chars, i + 1),
                    Some('{') => "}",
                    _ => "$'",
                };
                push!(frame, None);
                i += 1;
            }
        } else if ch == '"' && (allow_single || top == "\"}") {
            push!("\"", None);
        } else if ch == '\'' && allow_single {
            push!("'", None);
        } else if ch == '(' && in_command && word_start && at(chars, i + 1) == Some('(') {
            if let Some(&end) = settled.get(&i) {
                i = end + 1;
                continue;
            }
            push_arithmetic!(i);
            i += 1;
        } else if ch == '(' && (in_command || in_arithmetic) {
            push!(
                if in_arithmetic {
                    "a)"
                } else if word_start {
                    ")"
                } else {
                    "w)"
                },
                None
            );
        } else if ch == '<' && at(chars, i + 1) == Some('<') && in_command {
            if at(chars, i + 2) == Some('<') {
                i += 2;
            } else {
                let strip_tabs = at(chars, i + 2) == Some('-');
                match read_heredoc_delimiter(
                    rules,
                    chars,
                    i + if strip_tabs { 3 } else { 2 },
                    strip_tabs,
                ) {
                    Some((heredoc, end)) => {
                        if let Some(frame) = heredoc_frames.last_mut() {
                            frame.push(heredoc);
                        }
                        i = end.saturating_sub(1);
                    }
                    None => i += 1,
                }
            }
        } else if ch == '\n' && in_command && heredoc_frames.last().is_some_and(|f| !f.is_empty()) {
            let frame = heredoc_frames
                .last_mut()
                .map(std::mem::take)
                .unwrap_or_default();
            let Some(end) = heredoc_body_end(chars, i + 1, &frame) else {
                return chars.len();
            };
            i = end.saturating_sub(1);
        } else if ch == '#' && in_command && word_start {
            let Some(newline) = find_from(chars, '\n', i + 1) else {
                return chars.len();
            };
            i = newline - 1;
        }
        if stack.is_empty() {
            return i;
        }
        if ch != '#' && !(ch == '\\' && at(chars, i) == Some('\n')) {
            word_start = pair == Some('(')
                || ch == ')' && top == ")"
                || in_command && (rules.separates(ch) || ";&|(".contains(ch));
        }
        i += 1;
    }
    chars.len()
}

re!(
    REDIRECTION_PREFIX,
    r"^(?:(?:(?:[0-9]+|\*|\{[A-Za-z_][A-Za-z0-9_]*\})?[<>]*)|&>?)$"
);
re!(WINDOWS_PATH_START, r"^(?:[A-Za-z]:|\.{1,2})(?:\\[^\s]*)?$");

fn ansi_escape(c: char) -> Option<char> {
    Some(match c {
        'a' => '\u{7}',
        'b' => '\u{8}',
        'e' | 'E' => '\u{1b}',
        'f' => '\u{c}',
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'v' => '\u{b}',
        '\\' | '\'' | '"' | '?' => c,
        _ => return None,
    })
}

/// A run of `\xNN` and `\NNN` escapes: the bytes and the characters read.
fn ansi_byte_run(chars: &[char], from: usize) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    let mut i = from;
    while at(chars, i) == Some('\\') {
        let (radix, first, max) = if at(chars, i + 1) == Some('x') {
            (16, i + 2, 2)
        } else {
            (8, i + 1, 3)
        };
        let digits: u32 = chars
            .iter()
            .skip(first)
            .take(max)
            .map_while(|c| c.to_digit(radix))
            .fold(0, |value, digit| value * radix + digit);
        let length = chars
            .iter()
            .skip(first)
            .take(max)
            .take_while(|c| c.is_digit(radix))
            .count();
        if length == 0 {
            break;
        }
        bytes.push((digits & 0xff) as u8);
        i = first + length;
    }
    (bytes, i - from)
}

/// `\uXXXX` or `\UXXXXXXXX`: the character and the characters read.
fn ansi_unicode(chars: &[char], from: usize) -> Option<(char, usize)> {
    let max = match (at(chars, from), at(chars, from + 1)) {
        (Some('\\'), Some('u')) => 4,
        (Some('\\'), Some('U')) => 8,
        _ => return None,
    };
    let digits: Vec<u32> = chars
        .iter()
        .skip(from + 2)
        .take(max)
        .map_while(|c| c.to_digit(16))
        .collect();
    if digits.is_empty() {
        return None;
    }
    let code = digits
        .iter()
        .fold(0u32, |value, digit| value.wrapping_mul(16) + digit);
    char::from_u32(code).map(|c| (c, digits.len() + 2))
}

/// The words of one command; `None` when quoting does not close.
#[allow(clippy::too_many_lines)]
fn tokenize(rules: Rules, command: &str, mut syntax: Option<&mut Syntax>) -> Option<Vec<String>> {
    let input: Vec<char> = command.trim().chars().collect();
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<Quote> = None;
    let mut escaping = false;
    let mut backticks = false;
    let mut depth = 0usize;
    let mut expansion_depths: Vec<usize> = Vec::new();
    let mut started = false;
    let mut quoted = false;
    macro_rules! push_token {
        ($end:expr) => {{
            if let Some(syntax) = syntax.as_deref_mut() {
                if quoted && let Some(flag) = syntax.redirections.get_mut(&tokens.len()) {
                    *flag = true;
                }
                syntax.token_ends.push($end);
            }
            tokens.push(std::mem::take(&mut current));
        }};
    }
    let mut index = 0;
    while index < input.len() {
        let c = input[index];
        let next = at(&input, index + 1);
        if escaping {
            current.push(c);
            escaping = false;
            started = true;
            quoted = true;
            index += 1;
            continue;
        }
        if c == '\\' && quote == Some(Quote::Ansi) {
            let (bytes, read) = ansi_byte_run(&input, index);
            if read > 0 {
                current.push_str(&String::from_utf8_lossy(&bytes));
                index += read;
                continue;
            }
            if let Some((decoded, read)) = ansi_unicode(&input, index) {
                current.push(decoded);
                index += read;
                continue;
            }
            let next = next?;
            match ansi_escape(next) {
                Some(decoded) => current.push(decoded),
                None => {
                    current.push('\\');
                    current.push(next);
                }
            }
            index += 2;
            continue;
        }
        if c == '\\' && quote != Some(Quote::Single) {
            let windows_path = quote.is_none()
                && (rules.payload == Some(Shell::Windows)
                    || WINDOWS_PATH_START.hits(&current)
                    || !rules.separates(next.unwrap_or(' '))
                        && tokens.first().is_some_and(|first| {
                            let name = first.rsplit(['\\', '/']).next().unwrap_or_default();
                            WINDOWS_SHELL_PROGRAMS.contains(&name.to_lowercase().as_str())
                        }));
            if (quote == Some(Quote::Double) || windows_path)
                && next.is_some_and(|n| !matches!(n, '"' | '\\' | '$' | '`' | '\n'))
            {
                current.push(c);
                started = true;
                index += 1;
                continue;
            }
            escaping = true;
            started = true;
            index += 1;
            continue;
        }
        if backticks {
            current.push(c);
            if c == '`' {
                backticks = false;
            }
            started = true;
            index += 1;
            continue;
        }
        if c == '`'
            && matches!(quote, None | Some(Quote::Double))
            && let Some(syntax) = syntax.as_deref_mut()
        {
            syntax.substitution = true;
        }
        if let Some(open) = quote {
            if c == open.closer() {
                quote = None;
            } else {
                let end = quoted_expansion_end(rules, &input, index, quote, syntax.as_deref_mut());
                if end == index {
                    current.push(c);
                } else {
                    current.extend(&input[index..(end + 1).min(input.len())]);
                }
                index = end;
            }
            started = true;
            index += 1;
            continue;
        }
        if c == '`' {
            current.push(c);
            backticks = true;
            started = true;
            index += 1;
            continue;
        }
        let in_parameter = expansion_depths.last() == Some(&depth);
        if c == '$' && next == Some('{') {
            current.push_str("${");
            expansion_depths.push(depth);
            started = true;
            index += 2;
            continue;
        }
        if c == '{' && in_parameter {
            current.push(c);
            expansion_depths.push(depth);
            started = true;
            index += 1;
            continue;
        }
        if c == '}' && in_parameter {
            current.push(c);
            expansion_depths.pop();
            started = true;
            index += 1;
            continue;
        }
        if (c == '$' || in_parameter && matches!(c, '<' | '>')) && next == Some('(') {
            if c == '$'
                && at(&input, index + 2) != Some('(')
                && let Some(syntax) = syntax.as_deref_mut()
            {
                syntax.substitution = true;
            }
            current.push(c);
            current.push('(');
            depth += 1;
            started = true;
            index += 2;
            continue;
        }
        if c == '(' && !in_parameter {
            current.push(c);
            depth += 1;
            started = true;
            index += 1;
            continue;
        }
        if c == ')' && !in_parameter && depth > 0 {
            current.push(c);
            depth -= 1;
            started = true;
            index += 1;
            continue;
        }
        if c == '$' && next == Some('$') {
            current.push_str("$$");
            started = true;
            index += 2;
            continue;
        }
        if c == '$' && matches!(next, Some('\'' | '"')) {
            quote = Some(if next == Some('\'') {
                Quote::Ansi
            } else {
                Quote::Double
            });
            started = true;
            quoted = true;
            index += 2;
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(if c == '"' {
                Quote::Double
            } else {
                Quote::Single
            });
            started = true;
            quoted = true;
            index += 1;
            continue;
        }
        let outside = depth == 0 && expansion_depths.is_empty();
        if outside
            && started
            && (matches!(c, '<' | '>') && (quoted || !REDIRECTION_PREFIX.hits(&current))
                || c == '&' && next == Some('>'))
        {
            push_token!(index);
            quoted = false;
        }
        if outside
            && matches!(c, '<' | '>')
            && !quoted
            && REDIRECTION_PREFIX.hits(&current)
            && let Some(syntax) = syntax.as_deref_mut()
        {
            syntax.redirections.insert(tokens.len(), false);
        }
        if rules.separates(c) {
            if !outside {
                current.push(c);
                started = true;
            } else if started {
                push_token!(index);
                started = false;
                quoted = false;
            }
            index += 1;
            continue;
        }
        current.push(c);
        started = true;
        index += 1;
    }
    if quote.is_some() || escaping || backticks || depth > 0 || !expansion_depths.is_empty() {
        return None;
    }
    if started {
        push_token!(input.len());
    }
    Some(tokens)
}

#[derive(Debug, Clone)]
struct Heredoc {
    delimiter: String,
    strip_tabs: bool,
    quoted: bool,
}

/// The end of the `$'...'` span starting at `from`.
fn ansi_span_end(chars: &[char], from: usize) -> Option<usize> {
    let mut i = from + 2;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            '\'' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

fn read_heredoc_delimiter(
    rules: Rules,
    command: &[char],
    start: usize,
    strip_tabs: bool,
) -> Option<(Heredoc, usize)> {
    let mut index = start;
    while matches!(at(command, index), Some(' ' | '\t')) {
        index += 1;
    }
    let word_start = index;
    let mut delimiter = String::new();
    let mut quote: Option<char> = None;
    let mut escaping = false;
    let mut quoted = false;
    while index < command.len() {
        let c = command[index];
        if escaping {
            if quote == Some('"') && !"$`\"\\\n".contains(c) {
                delimiter.push('\\');
            }
            delimiter.push(c);
            escaping = false;
        } else if c == '\\' && quote != Some('\'') {
            escaping = true;
            quoted = true;
        } else if let Some(open) = quote {
            if c == open {
                quote = None;
            } else {
                delimiter.push(c);
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
            quoted = true;
        } else if c == '$' && at(command, index + 1) == Some('$') {
            delimiter.push_str("$$");
            index += 1;
        } else if c == '$' && at(command, index + 1) == Some('\'') {
            let end = ansi_span_end(command, index)?;
            let span = text_of(&command[index..end]);
            if let Some(word) = tokenize(rules, &span, None).and_then(|t| t.into_iter().next()) {
                delimiter.push_str(&word);
            }
            quoted = true;
            index = end - 1;
        } else if c.is_whitespace() || ";&|<>()".contains(c) {
            break;
        } else {
            delimiter.push(c);
        }
        index += 1;
    }
    if index == word_start || quote.is_some() || escaping {
        return None;
    }
    Some((
        Heredoc {
            delimiter,
            strip_tabs,
            quoted,
        },
        index,
    ))
}

fn heredoc_body_end(command: &[char], start: usize, heredocs: &[Heredoc]) -> Option<usize> {
    let mut cursor = start;
    for heredoc in heredocs {
        let mut found = false;
        let mut continued = String::new();
        while cursor <= command.len() {
            let newline = find_from(command, '\n', cursor);
            let end = newline.unwrap_or(command.len());
            let raw = text_of(command.get(cursor..end).unwrap_or_default());
            let line = format!("{continued}{}", raw.strip_suffix('\r').unwrap_or(&raw));
            let compared = if heredoc.strip_tabs {
                line.trim_start_matches('\t')
            } else {
                line.as_str()
            };
            cursor = newline.map_or(command.len(), |n| n + 1);
            if compared == heredoc.delimiter {
                if !continued.is_empty() {
                    return None;
                }
                found = true;
                break;
            }
            let odd_slashes = (raw.len() - raw.trim_end_matches('\\').len()) % 2 == 1;
            continued = if !heredoc.quoted && odd_slashes {
                let mut kept = line.clone();
                kept.pop();
                kept
            } else {
                String::new()
            };
            if newline.is_none() {
                break;
            }
        }
        if !found {
            return None;
        }
    }
    Some(cursor)
}

struct Split {
    first: String,
    remaining: Option<String>,
    separator: Option<&'static str>,
}

fn separator_text(chars: &[char], index: usize, double: bool) -> &'static str {
    match (at(chars, index), double, at(chars, index + 1)) {
        (Some('&'), true, _) => "&&",
        (Some('|'), true, Some('&')) => "|&",
        (Some('|'), true, _) => "||",
        (Some('&'), ..) => "&",
        (Some('|'), ..) => "|",
        (Some(';'), ..) => ";",
        _ => "\n",
    }
}

fn without_comments(command: &[char], end: usize, comments: &[(usize, usize)]) -> String {
    let mut out = String::new();
    let mut cursor = 0;
    for &(start, stop) in comments {
        if start >= end {
            break;
        }
        out.extend(command.get(cursor..start).unwrap_or_default());
        cursor = stop.min(end);
    }
    out.extend(command.get(cursor..end).unwrap_or_default());
    out
}

/// Splits off the first command of a command line.
#[allow(clippy::too_many_lines)]
fn split_first(rules: Rules, command: &str) -> Split {
    let chars: Vec<char> = command.chars().collect();
    let mut quote: Option<Quote> = None;
    let mut here_string: Option<char> = None;
    let mut escaping = false;
    let mut backticks = false;
    let mut in_comment = false;
    let mut depth = 0usize;
    let mut expansion_depths: Vec<usize> = Vec::new();
    let mut heredocs: Vec<Heredoc> = Vec::new();
    let mut comments: Vec<(usize, usize)> = Vec::new();
    let mut comment_start = 0;
    let mut separator_before_heredocs: Option<(usize, bool)> = None;
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        let next = at(&chars, index + 1);
        let here = index;
        index += 1;
        if let Some(closer) = here_string {
            if c == closer && next == Some('@') && (here == 0 || chars[here - 1] == '\n') {
                here_string = None;
                index += 1;
            }
            continue;
        }
        if in_comment {
            if c != '\n' {
                continue;
            }
            in_comment = false;
            comments.push((comment_start, here));
        }
        if escaping {
            escaping = false;
            continue;
        }
        if c == '\\' && quote != Some(Quote::Single) {
            escaping = true;
            continue;
        }
        if backticks {
            if c == '`' {
                backticks = false;
            }
            continue;
        }
        if let Some(open) = quote {
            index = quoted_expansion_end(rules, &chars, here, quote, None) + 1;
            if c == open.closer() {
                quote = None;
            }
            continue;
        }
        if c == '$' && matches!(next, Some('$' | '\'')) {
            if next == Some('\'') {
                quote = Some(Quote::Ansi);
            }
            index += 1;
            continue;
        }
        if c == '@'
            && matches!(next, Some('"' | '\''))
            && (at(&chars, here + 2) == Some('\n')
                || at(&chars, here + 2) == Some('\r') && at(&chars, here + 3) == Some('\n'))
        {
            here_string = next;
            index += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(if c == '"' {
                Quote::Double
            } else {
                Quote::Single
            });
            continue;
        }
        if c == '`' {
            backticks = true;
            continue;
        }
        let in_parameter = expansion_depths.last() == Some(&depth);
        if c == '#'
            && !in_parameter
            && (here == 0 || rules.separates(chars[here - 1]) || ";&|(".contains(chars[here - 1]))
        {
            in_comment = true;
            comment_start = here;
            continue;
        }
        if c == '$' && next == Some('{') {
            expansion_depths.push(depth);
            index += 1;
            continue;
        }
        if c == '{' && in_parameter {
            expansion_depths.push(depth);
            continue;
        }
        if c == '}' && in_parameter {
            expansion_depths.pop();
            continue;
        }
        if matches!(c, '$' | '<' | '>') && next == Some('(') {
            depth += 1;
            index += 1;
            continue;
        }
        if c == '(' && !in_parameter {
            depth += 1;
            continue;
        }
        if c == ')' && !in_parameter && depth > 0 {
            depth -= 1;
            continue;
        }
        if depth > 0 || !expansion_depths.is_empty() {
            continue;
        }
        if c == '<' && next == Some('<') {
            if at(&chars, here + 2) == Some('<') {
                index += 2;
                continue;
            }
            let strip_tabs = at(&chars, here + 2) == Some('-');
            let Some((heredoc, end)) = read_heredoc_delimiter(
                rules,
                &chars,
                here + if strip_tabs { 3 } else { 2 },
                strip_tabs,
            ) else {
                return Split {
                    first: command.trim().to_owned(),
                    remaining: None,
                    separator: None,
                };
            };
            heredocs.push(heredoc);
            index = end;
            continue;
        }
        if c == '>' && next == Some('|') {
            index += 1;
            continue;
        }
        let double = c == '&' && next == Some('&') || c == '|' && matches!(next, Some('|' | '&'));
        let redirect_ampersand =
            c == '&' && (here > 0 && matches!(chars[here - 1], '>' | '<') || next == Some('>'));
        if !double && !";&|\n".contains(c) || redirect_ampersand {
            continue;
        }
        if c == '\n' && !heredocs.is_empty() {
            let cut = separator_before_heredocs.map_or(here, |(at, _)| at);
            let first = without_comments(&chars, cut, &comments)
                .trim_start()
                .to_owned();
            let before = separator_before_heredocs.map_or_else(String::new, |(at, double)| {
                text_of(&chars[at + if double { 2 } else { 1 }..here])
                    .trim()
                    .to_owned()
            });
            let following = heredoc_body_end(&chars, here + 1, &heredocs).and_then(|cursor| {
                let rest = text_of(chars.get(cursor..).unwrap_or_default());
                crate::text::trimmed(&rest).map(str::to_owned)
            });
            let remaining: Vec<String> = [Some(before), following]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect();
            return Split {
                first,
                remaining: (!remaining.is_empty()).then(|| remaining.join("\n")),
                separator: Some(
                    separator_before_heredocs
                        .map_or("\n", |(at, double)| separator_text(&chars, at, double)),
                ),
            };
        }
        if !heredocs.is_empty() {
            separator_before_heredocs.get_or_insert((here, double));
            if double {
                index += 1;
            }
            continue;
        }
        let first = without_comments(&chars, here, &comments)
            .trim_start()
            .to_owned();
        let after = here + if double { 2 } else { 1 };
        let rest = text_of(chars.get(after..).unwrap_or_default());
        return Split {
            first,
            remaining: crate::text::trimmed(&rest).map(str::to_owned),
            separator: Some(separator_text(&chars, here, double)),
        };
    }
    if in_comment {
        comments.push((comment_start, chars.len()));
    }
    Split {
        first: without_comments(&chars, chars.len(), &comments)
            .trim()
            .to_owned(),
        remaining: None,
        separator: None,
    }
}

fn without_leading_comments(command: &str) -> Option<&str> {
    let mut rest = command.trim_start();
    while rest.starts_with('#') {
        rest = rest.split_once('\n')?.1.trim_start();
    }
    (!rest.is_empty()).then_some(rest)
}

fn without_continuations(command: &str, join_crlf: bool) -> String {
    let chars: Vec<char> = command.chars().collect();
    let mut out = String::with_capacity(command.len());
    let mut quote: Option<Quote> = None;
    let mut escaping = false;
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        let next = at(&chars, index + 1);
        if escaping {
            out.push(c);
            escaping = false;
            index += 1;
            continue;
        }
        if c == '\\' && quote != Some(Quote::Single) {
            if quote != Some(Quote::Ansi) && next == Some('\n') {
                index += 2;
                continue;
            }
            if join_crlf
                && quote != Some(Quote::Ansi)
                && next == Some('\r')
                && at(&chars, index + 2) == Some('\n')
            {
                index += 3;
                continue;
            }
            out.push(c);
            escaping = true;
            index += 1;
            continue;
        }
        if let Some(open) = quote {
            if c == open.closer() {
                quote = None;
            }
        } else if c == '$' && matches!(next, Some('$' | '\'')) {
            if next == Some('\'') {
                quote = Some(Quote::Ansi);
            }
            out.push(c);
            out.extend(next);
            index += 2;
            continue;
        } else if c == '"' {
            quote = Some(Quote::Double);
        } else if c == '\'' {
            quote = Some(Quote::Single);
        }
        out.push(c);
        index += 1;
    }
    out
}

/// The index after a redirection at `index`, which may lie past the end.
fn after_redirection(
    tokens: &[String],
    index: usize,
    redirections: &HashMap<usize, bool>,
) -> Option<usize> {
    let quoted = *redirections.get(&index)?;
    let token = tokens.get(index)?;
    if token.starts_with("<(") || token.starts_with(">(") {
        return None;
    }
    let (_, attached) = redirection(token)?;
    Some(if !attached.is_empty() || quoted {
        index + 1
    } else if tokens.get(index + 1).is_none() {
        tokens.len() + 1
    } else {
        index + 2
    })
}

fn quote_word(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

fn serialize(tokens: &[String], start: usize, redirections: &HashMap<usize, bool>) -> String {
    tokens
        .iter()
        .enumerate()
        .skip(start)
        .map(|(index, token)| {
            let quoted = redirections.get(&index);
            let found = (quoted.is_some() && !token.starts_with("<(") && !token.starts_with(">("))
                .then(|| redirection(token))
                .flatten();
            match found {
                None => quote_word(token),
                Some((operator, operand)) => {
                    if !operand.is_empty() || quoted == Some(&true) {
                        format!("{operator}{}", quote_word(operand))
                    } else {
                        operator.to_owned()
                    }
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

re!(URI_SCHEME, r"^[A-Za-z][A-Za-z0-9+.-]*:(?:$|[^\\/])");

fn static_program(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || URI_SCHEME.hits(value) {
        return None;
    }
    let program = value.rsplit(['\\', '/']).next().filter(|p| !p.is_empty())?;
    let unusable = program.chars().any(char::is_whitespace) && !value.contains(['\\', '/'])
        || program
            .chars()
            .next()
            .is_some_and(|c| NON_PROGRAM_PREFIX.contains(c))
        || program
            .chars()
            .next_back()
            .is_some_and(|c| NON_PROGRAM_SUFFIX.contains(c));
    (!unusable).then(|| program.to_owned())
}

fn named(value: &str) -> Found {
    static_program(value).map(Program::Name)
}

fn leading_power_shell_literal(command: &str) -> Found {
    let input = command.trim_start();
    let mut chars = input.chars().peekable();
    let quote = chars.peek().copied()?;
    if quote != '"' && quote != '\'' {
        let token = input.split(char::is_whitespace).next().unwrap_or_default();
        let stop = token
            .char_indices()
            .find(|(_, c)| ";|&'\"`$({‘’‚‛“”„".contains(*c));
        return named(match stop {
            Some((at, c)) if ";|&".contains(c) => &token[..at],
            _ => token,
        });
    }
    chars.next();
    let mut value = String::new();
    while let Some(c) = chars.next() {
        if quote == '"' && c == '`' && chars.peek().is_some() {
            value.extend(chars.next());
            continue;
        }
        if c == quote {
            if quote == '\'' && chars.peek() == Some(&'\'') {
                value.push('\'');
                chars.next();
                continue;
            }
            return named(&value);
        }
        value.push(c);
    }
    None
}

/// `& "C:\tool.exe"`; `None` when the line is not a call.
fn call_operator(command: &str) -> Option<Found> {
    let rest = command.trim_start().strip_prefix('&')?;
    let first = rest.chars().next()?;
    if !first.is_whitespace() && first != '"' && first != '\'' {
        return None;
    }
    Some(leading_power_shell_literal(rest.trim_start()))
}

re!(
    ASSIGNMENT,
    r"(?i)^\s*\$(?:(env|global|local|script):)?[A-Za-z_][A-Za-z0-9_]*\s*=\s*"
);
re!(HASH_LITERAL, r"(?i)^(?:\[ordered\]\s*)?@\s*[\{(]");
re!(
    DIRECT_COMMAND,
    r"^(?:@?\(\s*)?([A-Za-z][A-Za-z0-9_.-]*)(?-u:\b)"
);

struct Reader;

impl Reader {
    fn program(
        rules: Rules,
        command: &str,
        depth: usize,
        context: Context,
        segments: usize,
        after_or: bool,
    ) -> Found {
        if segments == 0 {
            return None;
        }
        if let Some(called) = call_operator(command) {
            return called;
        }
        Self::parse(rules, command, depth, context, segments, after_or).or_else(|| {
            (context == Context::Shell)
                .then(|| Self::aliased(rules, command))
                .flatten()
        })
    }

    fn payload(shell: Shell, script: &str, depth: usize, segments: usize) -> Found {
        let rules = Rules {
            posix_words: shell == Shell::Posix,
            payload: Some(shell),
        };
        Self::program(rules, script, depth + 1, Context::Shell, segments, false)
    }

    /// A PowerShell assignment; `None` when the line is not one.
    fn assignment(
        rules: Rules,
        command: &str,
        depth: usize,
        remaining: Option<&str>,
        segments: usize,
    ) -> Option<Found> {
        let found = ASSIGNMENT.as_ref()?.captures(command)?;
        let value = command[found.get(0)?.end()..].trim();
        let rest = || {
            remaining.and_then(|remaining| {
                Self::program(rules, remaining, depth, Context::Shell, segments - 1, false)
            })
        };
        if found
            .get(1)
            .is_some_and(|scope| scope.as_str().eq_ignore_ascii_case("env"))
        {
            return Some(rest());
        }
        if HASH_LITERAL.hits(value) {
            return Some(None);
        }
        if let Some(called) = call_operator(value) {
            return Some(called);
        }
        let direct = DIRECT_COMMAND
            .as_ref()
            .and_then(|r| r.captures(value))
            .and_then(|c| c.get(1))
            .map(|m| m.as_str());
        if let Some(direct) = direct.filter(|d| !listed(NON_DESCRIPTIVE, &d.to_lowercase())) {
            let parsed = Self::program(rules, value, depth + 1, Context::Shell, segments, false);
            return Some(parsed.or_else(|| Some(Program::Name(direct.to_owned()))));
        }
        Some(rest())
    }

    #[allow(clippy::too_many_arguments)]
    fn windows_payload(
        rules: Rules,
        shell: &str,
        tokens: &[String],
        redirections: &HashMap<usize, bool>,
        text_after: &dyn Fn(usize) -> String,
        start: usize,
        depth: usize,
        split: &Split,
        segments: usize,
    ) -> Option<Found> {
        let script = |text: &str| {
            let joined = match (&split.remaining, split.separator) {
                (Some(remaining), Some(separator)) => format!("{text} {separator} {remaining}"),
                _ => text.to_owned(),
            };
            Self::payload(Shell::Windows, &joined, depth, segments)
        };
        let payload = |from: usize, first: Option<&str>| -> Found {
            let first = first.filter(|f| !f.is_empty())?;
            if from + 1 < tokens.len() && !rules.any_separator(first) {
                script(&format!(
                    "{first} {}",
                    serialize(tokens, from + 1, redirections)
                ))
            } else {
                script(first)
            }
        };
        let token = |i: usize| tokens.get(i).map(String::as_str);
        let command_line = |text: &str| -> Option<String> {
            let last = text.rfind('"')?;
            (text.starts_with("\"\"") && last > 1)
                .then(|| format!("{}{}", &text[1..last], &text[last + 1..]))
        };
        if shell == "cmd" || shell == "cmd.exe" {
            for (index, word) in tokens.iter().enumerate().skip(start) {
                let option = word.to_lowercase();
                if option.len() > 2 && (option.starts_with("/c") || option.starts_with("/k")) {
                    let after = text_after(index - 1);
                    let line = command_line(after.get(2..).unwrap_or_default());
                    return Some(
                        line.and_then(|line| script(&line))
                            .or_else(|| payload(index, word.get(2..))),
                    );
                }
                if option != "/c" && option != "/k" {
                    continue;
                }
                let line = command_line(&text_after(index));
                return Some(
                    line.and_then(|line| script(&line))
                        .or_else(|| payload(index + 1, token(index + 1))),
                );
            }
            return None;
        }
        let mut index = start;
        while index < tokens.len() {
            let option = tokens[index].as_str();
            let parameter = power_shell_parameter(option);
            if parameter == Some("command") {
                return Some(if token(index + 1) == Some("-") {
                    None
                } else {
                    payload(index + 1, token(index + 1))
                });
            }
            if parameter == Some("file") {
                let file = token(index + 1).unwrap_or_default();
                return Some(if file == "-" { None } else { named(file) });
            }
            if parameter == Some("encodedcommand") || is_pwsh_version(shell, parameter) {
                return Some(None);
            }
            if parameter.is_some_and(|p| POWERSHELL_OPTIONS_WITH_VALUE.contains(&p)) {
                index += 2;
                continue;
            }
            if parameter.is_some_and(|p| POWERSHELL_FLAGS.contains(&p)) {
                index += 1;
                continue;
            }
            if !option.starts_with('-') {
                return Some(named(option));
            }
            index += 1;
        }
        None
    }

    fn start_process(tokens: &[String], start: usize) -> Found {
        let mut index = start;
        while index < tokens.len() {
            let token = tokens[index].as_str();
            let option = token.to_lowercase();
            if option == "-filepath" {
                return named(tokens.get(index + 1).map_or("", String::as_str));
            }
            if START_PROCESS_FLAGS.contains(&option.as_str()) {
                index += 1;
                continue;
            }
            if START_PROCESS_OPTIONS_WITH_VALUE.contains(&option.as_str()) {
                tokens.get(index + 1)?;
                index += 2;
                continue;
            }
            if token.starts_with('-') {
                return None;
            }
            return named(token);
        }
        None
    }

    /// A program run through a variable assigned earlier (`T=git; $T status`).
    fn aliased(rules: Rules, command: &str) -> Found {
        let mut aliases: HashMap<String, String> = HashMap::new();
        let mut remaining = Some(command.to_owned());
        let mut flow = 0usize;
        for _ in 0..MAX_COMMAND_SEGMENTS {
            let current = remaining.take().filter(|r| !r.is_empty())?;
            let split = split_first(rules, without_leading_comments(&current)?);
            let first = without_continuations(&split.first, true);
            let mut syntax = Syntax::default();
            let tokens = tokenize(rules, &first, Some(&mut syntax))?;
            let token = |i: usize| tokens.get(i).map_or("", String::as_str);
            let mut index = usize::from(matches!(token(0), "do" | "then"));
            while index < tokens.len() {
                if let Some(next) = after_redirection(&tokens, index, &syntax.redirections)
                    && next <= tokens.len()
                {
                    index = next;
                    continue;
                }
                if is_assignment(token(index)) {
                    index += 1;
                    continue;
                }
                break;
            }
            if let Some(program) = referenced_alias(token(index)).and_then(|n| aliases.get(n)) {
                return program_for_segment(
                    Some(Program::Name(program.clone())),
                    split.remaining.as_deref(),
                );
            }
            if syntax.substitution {
                return None;
            }
            let leading = token(0);
            if matches!(leading, "fi" | "done" | "esac") {
                flow = flow.saturating_sub(1);
            }
            if matches!(
                leading,
                "if" | "for" | "while" | "until" | "select" | "case"
            ) {
                flow += 1;
            }
            if flow == 0 && leading == "unset" {
                for name in tokens.iter().skip(1) {
                    aliases.remove(name);
                }
            }
            let from = usize::from(leading == "export");
            let assignments: Vec<_> = tokens
                .iter()
                .skip(from)
                .map(|t| Self::literal_assignment(rules, t))
                .collect();
            if flow == 0 && !assignments.is_empty() && assignments.iter().all(Option::is_some) {
                for (name, program) in assignments.into_iter().flatten() {
                    match program {
                        Some(program) => aliases.insert(name, program),
                        None => aliases.remove(&name),
                    };
                }
            }
            remaining = split.remaining;
        }
        None
    }

    fn literal_assignment(rules: Rules, token: &str) -> Option<(String, Option<String>)> {
        let (name, value) = token.split_once('=')?;
        if !is_identifier(name) {
            return None;
        }
        let name = name.to_owned();
        let value = value.trim();
        if value.is_empty() || value.contains(['$', '`']) {
            return Some((name, None));
        }
        let value = if let Some(array) = value.strip_prefix('(').and_then(|v| v.strip_suffix(')')) {
            tokenize(rules, array, None)
                .and_then(|t| t.into_iter().next())
                .unwrap_or_default()
        } else if value.chars().any(char::is_whitespace) && !value.contains(['\\', '/']) {
            return Some((name, None));
        } else {
            value.to_owned()
        };
        Some((name, static_program(&value)))
    }

    #[allow(clippy::too_many_arguments)]
    fn wrapped_shell(
        rules: Rules,
        wrapper: &str,
        tokens: &[String],
        redirections: &HashMap<usize, bool>,
        start: usize,
        depth: usize,
        split: &Split,
        segments: usize,
        after_or: bool,
    ) -> Found {
        let skip = |from: usize| -> Option<usize> {
            let mut next = from;
            while next < tokens.len() {
                let Some(after) = after_redirection(tokens, next, redirections) else {
                    break;
                };
                if after > tokens.len() {
                    return None;
                }
                next = after;
            }
            Some(next)
        };
        let remaining = split.remaining.as_deref();
        let or = split.separator == Some("||");
        let index = match wrapper_target(wrapper, tokens, start, &skip)? {
            Target::Lookup => {
                return Self::program(rules, remaining?, depth, Context::Shell, segments - 1, or);
            }
            Target::Word(index) => index,
        };
        let target = tokens.get(index)?;
        if is_assignment(target) {
            return None;
        }
        let context = if wrapper == "exec" {
            Context::Exec
        } else {
            Context::Shell
        };
        let found = Self::program(
            rules,
            &serialize(tokens, index, redirections),
            depth + 1,
            context,
            segments,
            false,
        );
        if found.is_some() {
            return program_for_segment(found, remaining);
        }
        let skippable = wrapper != "exec"
            && !target.is_empty()
            && *target == target.to_lowercase()
            && listed(NON_DESCRIPTIVE, target)
            && (!listed(TERMINAL_PROGRAMS, target)
                || is_or_guard_exit(target, split.separator, after_or))
            && !((target == "true" || target == ":") && or);
        if !skippable {
            return None;
        }
        Self::program(rules, remaining?, depth, Context::Shell, segments - 1, or)
    }

    #[allow(clippy::too_many_lines)]
    fn parse(
        rules: Rules,
        command: &str,
        depth: usize,
        context: Context,
        segments: usize,
        after_or: bool,
    ) -> Found {
        if depth >= 8 || segments == 0 {
            return None;
        }
        let command = without_leading_comments(command)?;
        if BLOCK_KEYWORD.hits(command)
            || FUNCTION_DEFINITION.hits(command)
            || command.starts_with("[[")
        {
            return None;
        }
        let split = split_first(rules, command);
        let remaining = split.remaining.as_deref();
        let next_segment = |context: Context, or: bool| {
            remaining.and_then(|remaining| {
                Self::program(rules, remaining, depth, context, segments - 1, or)
            })
        };
        if context == Context::Shell
            && let Some(negated) = NEGATED
                .as_ref()
                .and_then(|r| r.captures(&split.first))
                .and_then(|c| c.get(1))
        {
            return Self::program(rules, negated.as_str(), depth + 1, Context::Shell, 1, false);
        }
        if HERE_STRING.hits(split.first.trim_start()) {
            return next_segment(Context::Shell, false);
        }
        if let Some(found) = Self::assignment(rules, &split.first, depth, remaining, segments) {
            return found;
        }
        let windows_path = WINDOWS_RELATIVE
            .as_ref()
            .and_then(|r| r.captures(&split.first))
            .or_else(|| {
                if rules.payload != Some(Shell::Windows) {
                    return None;
                }
                let found = WINDOWS_PAYLOAD_PATH.as_ref()?.captures(&split.first)?;
                let end = found.get(0)?.end();
                split.first[end..]
                    .chars()
                    .next()
                    .is_none_or(|c| c.is_whitespace() || ";|&<>".contains(c))
                    .then_some(found)
            })
            .and_then(|c| c.get(1));
        if let Some(path) = windows_path {
            return named(path.as_str());
        }
        let text = without_continuations(&split.first, true).trim().to_owned();
        let mut syntax = Syntax::default();
        let tokens = tokenize(rules, &text, Some(&mut syntax))?;
        if tokens.len() == 1 {
            let trimmed = split.first.trim_start();
            let trimmed = trimmed.strip_prefix('$').unwrap_or(trimmed);
            let word = &tokens[0];
            if trimmed.starts_with(['"', '\''])
                && (word.contains(['(', ')', '=']) || rules.any_separator(word))
                && !word.contains(['\\', '/'])
            {
                return next_segment(context, false);
            }
        }
        let redirections = &syntax.redirections;
        let text_chars: Vec<char> = text.chars().collect();
        let mut index = 0;
        let mut wrapper: Option<Wrapper> = None;
        let mut execution = context;
        let mut assigned = false;
        let mut redirected = false;
        let or = split.separator == Some("||");
        let pipe = split.separator.is_some_and(|s| s.starts_with('|'));
        while index < tokens.len() {
            let token = tokens[index].as_str();
            if token.is_empty() {
                return None;
            }
            if let Some(next) = after_redirection(&tokens, index, redirections) {
                if next > tokens.len() {
                    return None;
                }
                redirected = true;
                index = next;
                continue;
            }
            if is_assignment(token) {
                assigned = true;
                index += 1;
                continue;
            }
            if execution == Context::Shell && token == ":" {
                return (!or).then(|| next_segment(execution, false)).flatten();
            }
            let first_char = token.chars().next().unwrap_or_default();
            if NON_PROGRAM_PREFIX.contains(first_char)
                && !(token.starts_with('$') && token.contains('/'))
            {
                let probe = execution == Context::Shell && token.starts_with('[')
                    || wrapper == Some(Wrapper::Sudo)
                        && SKIPPABLE_SUDO_PROBES.contains(&token)
                        && (token != "[[" || tokens.iter().skip(index + 1).any(|t| t == "]]"));
                return probe.then(|| next_segment(Context::Shell, or)).flatten();
            }
            let program = token.rsplit(['\\', '/']).next().unwrap_or_default();
            let unqualified = token == program;
            if program == "env" || program == "sudo" {
                wrapper = Some(if program == "env" {
                    Wrapper::Env
                } else {
                    Wrapper::Sudo
                });
                execution = Context::Exec;
                index += 1;
                continue;
            }
            if wrapper.is_some() && token == "--" {
                wrapper = None;
                index += 1;
                continue;
            }
            if let Some(current) = wrapper
                && token.starts_with('-')
            {
                match wrapper_option(current, token, tokens.get(index + 1).map(String::as_str))? {
                    WrapperOption::Command(line) => {
                        return Self::program(rules, &line, depth + 1, execution, segments, false);
                    }
                    WrapperOption::Skip(words) => index += words,
                }
                continue;
            }
            let shell_name = strip_exe(program).to_lowercase();
            if SHELL_PROGRAMS.contains(&shell_name.as_str())
                && let Some((word, offset)) = shell_invocation(&shell_name, &tokens, index + 1)
            {
                let script = tokens
                    .get(word)
                    .and_then(|t| t.get(offset..))
                    .filter(|s| !s.is_empty())?;
                let shell = if shell_name == "fish" {
                    Shell::Fish
                } else {
                    Shell::Posix
                };
                let found = Self::payload(shell, script, depth, segments);
                return program_for_segment(found, remaining);
            }
            let lower = program.to_lowercase();
            if WINDOWS_SHELL_PROGRAMS.contains(&lower.as_str()) {
                let after = |i: usize| {
                    let end = syntax
                        .token_ends
                        .get(i)
                        .copied()
                        .unwrap_or(text_chars.len());
                    text_of(text_chars.get(end..).unwrap_or_default())
                        .trim()
                        .to_owned()
                };
                if let Some(found) = Self::windows_payload(
                    rules,
                    &lower,
                    &tokens,
                    redirections,
                    &after,
                    index + 1,
                    depth,
                    &split,
                    segments,
                ) {
                    return found;
                }
            }
            if lower == "start-process"
                && let Some(started) = Self::start_process(&tokens, index + 1)
            {
                return Some(started);
            }
            if execution == Context::Shell
                && unqualified
                && SHELL_PRECOMMAND_MODIFIERS.contains(&program)
            {
                index += 1;
                let next = |i: usize| tokens.get(i).map(String::as_str);
                if program == "time" && next(index) == Some("-p") {
                    index += 1;
                }
                if program == "time" && next(index) == Some("--") {
                    index += 1;
                }
                if next(index).is_some_and(|t| t.starts_with('-')) {
                    return None;
                }
                continue;
            }
            match wrapped_command(program, &tokens, index) {
                Some(Wrapped::Script(script)) => {
                    let found = Self::payload(Shell::Posix, &script, depth, segments);
                    if found.is_some() {
                        return program_for_segment(found, remaining);
                    }
                }
                Some(Wrapped::Word(target)) => {
                    let found = Self::program(
                        rules,
                        &serialize(&tokens, target, redirections),
                        depth + 1,
                        Context::Exec,
                        segments,
                        false,
                    );
                    if found.is_some() {
                        return program_for_segment(found, remaining);
                    }
                }
                None => {}
            }
            if unqualified && matches!(program, "builtin" | "command" | "exec") {
                return Self::wrapped_shell(
                    rules,
                    program,
                    &tokens,
                    redirections,
                    index + 1,
                    depth,
                    &split,
                    segments,
                    after_or,
                );
            }
            if (execution == Context::Shell
                || wrapper == Some(Wrapper::Sudo) && SKIPPABLE_SUDO_PROBES.contains(&program))
                && unqualified
                && listed(NON_DESCRIPTIVE, program)
                && (!listed(TERMINAL_PROGRAMS, program)
                    || program == "false" && split.separator != Some("&&")
                    || is_or_guard_exit(program, split.separator, after_or))
                && !(execution == Context::Shell && program == "true" && or)
                && remaining.is_some()
            {
                if syntax.substitution
                    && matches!(
                        program,
                        "declare" | "export" | "local" | "readonly" | "typeset"
                    )
                {
                    return Some(Program::Generic);
                }
                return next_segment(Context::Shell, program != "false" && or);
            }
            if execution == Context::Shell
                && unqualified
                && POWERSHELL_SETUP_PROGRAMS.contains(&lower.as_str())
                && remaining.is_some()
            {
                return next_segment(Context::Shell, false);
            }
            if program.is_empty()
                || unqualified && listed(NON_DESCRIPTIVE, program)
                || program
                    .chars()
                    .next()
                    .is_some_and(|c| NON_PROGRAM_PREFIX.contains(c))
                || program
                    .chars()
                    .next_back()
                    .is_some_and(|c| NON_PROGRAM_SUFFIX.contains(c))
                || program.ends_with("()")
                || program.strip_suffix("(){").is_some_and(is_identifier)
            {
                return None;
            }
            if LEAD_IN_PROGRAMS.contains(&lower.as_str())
                && (program == "mkdir" || redirections.is_empty())
                && !pipe
                && let Some(Program::Name(next)) = next_segment(Context::Shell, false)
                && !LEAD_IN_PROGRAMS.contains(&next.to_lowercase().as_str())
            {
                return Some(Program::Name(next));
            }
            return program_for_segment(Some(Program::Name(program.to_owned())), remaining);
        }
        if (assigned || redirected) && wrapper.is_none() && remaining.is_some() {
            if assigned && syntax.substitution {
                return Some(Program::Generic);
            }
            return next_segment(execution, execution == Context::Shell && or);
        }
        None
    }
}

re!(
    BLOCK_KEYWORD,
    r"(?i)^(?:catch|finally|for|foreach|function|if|param|switch|try|while)\s*[\{(]"
);
re!(
    FUNCTION_DEFINITION,
    r"^[A-Za-z_][A-Za-z0-9_]*\s*\(\s*\)\s*\{"
);
re!(NEGATED, r"^\s*!\s+(\S(?s:.)*)$");
re!(HERE_STRING, r#"^@["'](?:\r?\n)"#);
re!(
    WINDOWS_RELATIVE,
    r"(?i)^\s*((?:\.{1,2}|%[A-Za-z_][A-Za-z0-9_]*%|\$env:[A-Za-z_][A-Za-z0-9_]*)\\\S+)"
);
re!(
    WINDOWS_PAYLOAD_PATH,
    r"^\s*([A-Za-z0-9_.-]+(?:\\[A-Za-z0-9_.-]+)+)"
);

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `NAME=` or `NAME+=` at the start of a word.
fn is_assignment(token: &str) -> bool {
    token
        .split_once('=')
        .is_some_and(|(name, _)| is_identifier(name.strip_suffix('+').unwrap_or(name)))
}

fn referenced_alias(token: &str) -> Option<&str> {
    let rest = token.strip_prefix('$')?;
    let name = match rest.strip_prefix('{') {
        Some(braced) => {
            let inner = braced.strip_suffix('}')?;
            inner.strip_suffix("[@]").unwrap_or(inner)
        }
        None => rest,
    };
    is_identifier(name).then_some(name)
}

fn strip_exe(program: &str) -> &str {
    let at = program.len().saturating_sub(4);
    match program.get(at..) {
        Some(tail) if tail.eq_ignore_ascii_case(".exe") => &program[..at],
        _ => program,
    }
}

fn program_for_segment(program: Found, remaining: Option<&str>) -> Found {
    if program == Some(Program::Name("sleep".to_owned()))
        && remaining.and_then(without_leading_comments).is_some()
    {
        return Some(Program::Generic);
    }
    program
}

fn is_or_guard_exit(program: &str, separator: Option<&str>, after_or: bool) -> bool {
    after_or
        && matches!(program, "exit" | "return")
        && !separator.is_some_and(|s| s.starts_with('|'))
}

/// The program a command line is about, for `Running git`.
pub(crate) fn program_name(command: &str, windows_host: bool) -> Option<String> {
    let rules = Rules {
        posix_words: false,
        payload: windows_host.then_some(Shell::Windows),
    };
    match Reader::program(
        rules,
        command,
        0,
        Context::Shell,
        MAX_COMMAND_SEGMENTS,
        false,
    ) {
        Some(Program::Name(name)) => Some(name),
        _ => None,
    }
}

fn windows_script_index(shell: &str, tokens: &[String]) -> Option<usize> {
    let mut index = 1;
    while index < tokens.len() {
        let option = tokens[index].to_lowercase();
        if shell == "cmd" {
            if option == "/c" {
                return Some(index + 1);
            }
            if !option.starts_with('/') {
                return None;
            }
            index += 1;
            continue;
        }
        let parameter = power_shell_parameter(&option);
        if parameter == Some("command") {
            return (tokens.get(index + 1).is_none_or(|t| t != "-")).then_some(index + 1);
        }
        if is_pwsh_version(shell, parameter) {
            return None;
        }
        if parameter.is_some_and(|p| POWERSHELL_OPTIONS_WITH_VALUE.contains(&p)) {
            index += 2;
            continue;
        }
        if !parameter.is_some_and(|p| POWERSHELL_FLAGS.contains(&p)) {
            return None;
        }
        index += 1;
    }
    None
}

/// Whether `command` could possibly start with a shell wrapper name.
fn may_be_shell_wrapper(command: &str) -> bool {
    if !command.is_ascii() {
        return true;
    }
    let bytes = command.as_bytes();
    if bytes
        .iter()
        .any(|&b| matches!(b, b'\'' | b'"' | b'\\' | b'`'))
    {
        return true;
    }
    bytes.windows(2).any(|w| w.eq_ignore_ascii_case(b"sh"))
        || bytes.windows(3).any(|w| w.eq_ignore_ascii_case(b"cmd"))
}

/// The script inside `bash -lc "..."`, `cmd /c ...` or `pwsh -Command ...`.
fn without_shell_wrapper(command: &str) -> String {
    let trimmed = command.trim();
    if !may_be_shell_wrapper(trimmed) {
        return trimmed.to_owned();
    }
    let rules = Rules::default();
    let split = split_first(rules, trimmed);
    if split.remaining.is_some() || split.separator.is_some() {
        return trimmed.to_owned();
    }
    let joined = if trimmed.contains("\\\n") {
        without_continuations(trimmed, false)
    } else {
        trimmed.to_owned()
    };
    let executable = |tokens: &[String]| {
        tokens.first().map(|t| {
            t.rsplit(['\\', '/'])
                .next()
                .unwrap_or_default()
                .to_lowercase()
        })
    };
    let Some(mut tokens) = tokenize(rules, &joined, None) else {
        return trimmed.to_owned();
    };
    let Some(name) = executable(&tokens).filter(|n| !n.is_empty()) else {
        return trimmed.to_owned();
    };
    let program = name.strip_suffix(".exe").unwrap_or(&name).to_owned();
    if program.is_empty() {
        return trimmed.to_owned();
    }
    if joined != trimmed && WINDOWS_SHELL_PROGRAMS.contains(&name.as_str()) {
        match tokenize(rules, trimmed, None) {
            Some(again) if executable(&again).as_deref() == Some(&name) => tokens = again,
            _ => return trimmed.to_owned(),
        }
    }
    let is_slash_c = |t: &str| {
        t.get(..2)
            .is_some_and(|head| head.eq_ignore_ascii_case("/c"))
    };
    if program == "cmd" {
        let option = tokens
            .iter()
            .enumerate()
            .find(|(i, t)| *i > 0 && (!t.starts_with('/') || is_slash_c(t)))
            .map(|(i, t)| (i, t.clone()));
        if let Some((index, option)) = option
            && is_slash_c(&option)
            && option.len() > 2
        {
            tokens.splice(index..=index, ["/c".to_owned(), option[2..].to_owned()]);
        }
    }
    let shell = SHELL_PROGRAMS
        .contains(&program.as_str())
        .then(|| shell_invocation(&program, &tokens, 1))
        .flatten();
    let (index, offset) = match shell {
        Some((index, offset)) => (index, offset),
        None => {
            match WINDOWS_SHELL_PROGRAMS
                .contains(&name.as_str())
                .then(|| windows_script_index(&program, &tokens))
                .flatten()
            {
                Some(index) => (index, 0),
                None => return trimmed.to_owned(),
            }
        }
    };
    // Positional arguments can change what the script does.
    if index + 1 != tokens.len() {
        return trimmed.to_owned();
    }
    tokens
        .get(index)
        .and_then(|t| t.get(offset..))
        .and_then(crate::text::trimmed)
        .map_or_else(|| trimmed.to_owned(), str::to_owned)
}

/// Control characters as their pictures; tab and line breaks stay.
fn visible_controls(text: String) -> String {
    let hidden = |c: char| c.is_ascii_control() && !matches!(c, '\t' | '\n' | '\r');
    if !text.chars().any(hidden) {
        return text;
    }
    text.chars()
        .map(|c| match c {
            '\u{7f}' => '␡',
            c if hidden(c) => char::from_u32(0x2400 + u32::from(c)).unwrap_or(c),
            c => c,
        })
        .collect()
}

/// The command as a row shows it.
#[must_use]
pub fn display_text(command: &str) -> String {
    visible_controls(without_shell_wrapper(command))
}
