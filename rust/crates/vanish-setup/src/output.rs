//! Reads what a shell prints: when it is ready for input, the lines of the script, and its end.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::watch;
use vanish_terminal::types::EventBody;

use crate::text::grapheme_prefix;

const OUTPUT_LINE_MAX: usize = 400;
const PARTIAL_LINE_MAX: usize = 4_096;

// Line editors (zsh, fish, nu, Bash 5.1 and later) turn bracketed paste on when they start to
// read a command.
const PASTE_ON: &str = "\x1b[?2004h";
const PASTE_OFF: &str = "\x1b[?2004l";
/// Longer than one look at the processes of a terminal, so a startup prompt is seen as busy
/// first.
const SHELL_QUIET: Duration = Duration::from_secs(3);

/// Gets each line the script prints, without colors. It runs under the terminal manager's lock,
/// so it must not block or call the manager.
pub type LineSink = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Finished {
    /// `None` when the terminal exited or was closed before the script ended.
    pub exit_code: Option<i64>,
    pub duration: Duration,
    /// The command was never typed, because it was no longer allowed.
    pub skipped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Readiness {
    /// A line editor reads.
    Ready,
    /// Nothing happens and nothing runs: a shell without a line editor.
    Quiet,
    Exited,
}

/// The part that waits for the script to end.
struct Script {
    sentinel: String,
    /// The shell echoes typed input after its prompt or indent; a line ending with one of these
    /// there is the wrapper. Output that only ends like a script line (`}`, `end`) is not.
    echoed: Vec<String>,
    sink: Option<LineSink>,
    partial: String,
    /// The prompt is back only once bracketed paste is on again: zsh turns it on after drawing
    /// the prompt, Bash before it, often in a separate write.
    line_editor: bool,
    started: Instant,
}

#[derive(Default)]
struct State {
    reading: bool,
    carry: String,
    busy: bool,
    script: Option<Script>,
}

pub(crate) struct Watch {
    state: Mutex<State>,
    /// Counts events.
    activity: watch::Sender<u64>,
    ready: watch::Sender<Option<Readiness>>,
    finished: watch::Sender<Option<Finished>>,
    prompt: watch::Sender<bool>,
}

fn line_editor_reading(text: &str, previous: bool) -> bool {
    match (text.rfind(PASTE_ON), text.rfind(PASTE_OFF)) {
        (None, None) => previous,
        (on, off) => on > off,
    }
}

/// The end of `text`, at most `bytes` long.
fn tail(text: &str, bytes: usize) -> &str {
    let mut start = text.len().saturating_sub(bytes);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// What stands before the sentinel, and the exit code after it.
fn end<'a>(line: &'a str, sentinel: &str) -> Option<(&'a str, i64)> {
    line.match_indices(sentinel).find_map(|(at, _)| {
        let rest = &line[at + sentinel.len()..];
        let sign = usize::from(rest.starts_with('-'));
        let digits = rest[sign..].bytes().take_while(u8::is_ascii_digit).count();
        Some((&line[..at], rest[..sign + digits].parse().ok()?))
    })
}

/// The parts between cursor jumps: Windows' terminal sometimes jumps to the next line instead of
/// writing a line break.
fn rows(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let whole = rest?;
        let mut from = 0;
        while let Some(at) = whole[from..].find('\x1b').map(|at| from + at) {
            let Some(length) = sequence(&whole.as_bytes()[at..]) else {
                break;
            };
            from = at + length;
            if whole[at..from].starts_with("\x1b[") && whole[at..from].ends_with(['H', 'f']) {
                rest = Some(&whole[from..]);
                return Some(&whole[..at]);
            }
        }
        rest = None;
        Some(whole)
    })
}

/// The text without escape sequences and control characters. A sequence still open at the end
/// goes on in the next write, so none of it is text yet.
fn strip_controls(text: &str) -> String {
    let mut stripped = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\x1b') {
        stripped.push_str(&rest[..at]);
        match sequence(&rest.as_bytes()[at..]) {
            Some(length) => rest = &rest[at + length..],
            None => {
                rest = "";
                break;
            }
        }
    }
    stripped.push_str(rest);
    stripped.retain(|c| !matches!(c, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\x7f'));
    stripped
}

/// The length of the escape sequence `bytes` starts with (ECMA-48), `None` while it is open.
fn sequence(bytes: &[u8]) -> Option<usize> {
    let run = |from: usize, within: std::ops::RangeInclusive<u8>| {
        let taken = bytes.get(from..).unwrap_or_default();
        from + taken.iter().take_while(|b| within.contains(b)).count()
    };
    match bytes.get(1)? {
        b'[' => {
            let end = run(run(2, b'0'..=b'?'), b' '..=b'/');
            // Not a control sequence after all: only its start goes.
            Some(if (b'@'..=b'~').contains(bytes.get(end)?) {
                end + 1
            } else {
                2
            })
        }
        b']' => {
            let length = bytes[2..].iter().position(|b| matches!(b, 0x07 | 0x1b))?;
            let end = 2 + length;
            match (bytes[end], bytes.get(end + 1)) {
                (0x07, _) => Some(end + 1),
                (_, Some(b'\\')) => Some(end + 2),
                (_, None) => None,
                _ => Some(2),
            }
        }
        _ => {
            let end = run(1, b' '..=b'/');
            Some(if (b'0'..=b'~').contains(bytes.get(end)?) {
                end + 1
            } else {
                1
            })
        }
    }
}

impl Script {
    /// The exit code when the line says the script has ended.
    fn line(&self, raw: &str) -> Option<i64> {
        let end = end(raw, &self.sentinel);
        let printed = end.map_or(raw, |(before, _)| before);
        rows(printed).for_each(|row| self.print(row));
        end.map(|(_, code)| code)
    }

    fn print(&self, raw: &str) {
        let Some(sink) = &self.sink else {
            return;
        };
        let stripped = strip_controls(raw);
        let line = stripped.trim_end();
        let echo = |typed: &String| {
            line.strip_suffix(typed.as_str())
                .is_some_and(|before| before.is_empty() || before.ends_with(char::is_whitespace))
        };
        if !line.is_empty() && !line.contains(&self.sentinel) && !self.echoed.iter().any(echo) {
            sink(grapheme_prefix(line, OUTPUT_LINE_MAX));
        }
    }

    /// Takes output in and gives the exit code when the script's end is in it.
    fn output(&mut self, data: &str) -> Option<i64> {
        let mut text = std::mem::take(&mut self.partial);
        text.push_str(data);
        let mut ended = None;
        let mut rest = text.as_str();
        // A bare CR redraws progress in place; each redraw is a line of its own.
        while let Some(at) = rest.find(['\r', '\n']) {
            let code = self.line(&rest[..at]);
            ended = ended.or(code);
            let length = if rest[at..].starts_with("\r\n") { 2 } else { 1 };
            rest = &rest[at + length..];
        }
        self.partial = tail(rest, PARTIAL_LINE_MAX).to_owned();
        ended
    }
}

impl Watch {
    /// `sentinel` when the end of the script is wanted.
    pub(crate) fn new(sentinel: Option<String>, sink: Option<LineSink>) -> Self {
        let script = sentinel.map(|sentinel| Script {
            sentinel,
            echoed: Vec::new(),
            sink,
            partial: String::new(),
            line_editor: false,
            started: Instant::now(),
        });
        Self {
            state: Mutex::new(State {
                script,
                ..State::default()
            }),
            activity: watch::Sender::new(0),
            ready: watch::Sender::new(None),
            finished: watch::Sender::new(None),
            prompt: watch::Sender::new(false),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn finish(&self, state: &State, exit_code: Option<i64>, skipped: bool) {
        let duration = state
            .script
            .as_ref()
            .map_or(Duration::ZERO, |script| script.started.elapsed());
        self.finished.send_if_modified(|finished| {
            let first = finished.is_none();
            if first {
                *finished = Some(Finished {
                    exit_code,
                    duration,
                    skipped,
                });
            }
            first
        });
    }

    fn set_ready(&self, readiness: Readiness) {
        self.ready.send_if_modified(|ready| {
            let first = ready.is_none();
            if first {
                *ready = Some(readiness);
            }
            first
        });
    }

    pub(crate) fn event(&self, body: &EventBody) {
        let mut state = self.state();
        self.activity.send_modify(|count| *count += 1);
        match body {
            EventBody::Started { .. } => {
                state.busy = false;
                state.reading = false;
                state.carry.clear();
            }
            EventBody::Activity {
                has_running_subprocess,
                ..
            } => state.busy = *has_running_subprocess,
            EventBody::Exited { .. } | EventBody::Closed => {
                self.set_ready(Readiness::Exited);
                self.finish(&state, None, false);
                self.prompt.send_replace(true);
                return;
            }
            EventBody::Output { data } => {
                let mut text = std::mem::take(&mut state.carry);
                text.push_str(data);
                state.reading = line_editor_reading(&text, state.reading);
                tail(&text, PASTE_ON.len() - 1).clone_into(&mut state.carry);
                if let Some(code) = state.script.as_mut().and_then(|s| s.output(data)) {
                    self.finish(&state, Some(code), false);
                }
                let prompt = state.script.as_ref().is_some_and(|script| {
                    (state.reading || !script.line_editor)
                        && !strip_controls(&script.partial).is_empty()
                });
                if prompt && self.finished.borrow().is_some() {
                    self.prompt.send_replace(true);
                }
            }
            EventBody::Error { .. } | EventBody::Cleared { .. } => {}
        }
        if state.reading {
            self.set_ready(Readiness::Ready);
        }
    }

    pub(crate) fn set_echoed(&self, typed: &str) {
        if let Some(script) = &mut self.state().script {
            script.echoed = typed
                .split('\r')
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
        }
    }

    /// Programs the script runs can toggle bracketed paste too, so only the startup decides.
    pub(crate) fn expect_line_editor(&self) {
        if let Some(script) = &mut self.state().script {
            script.line_editor = true;
        }
    }

    /// The script will not run, or nobody can tell any more how it ends.
    pub(crate) fn abandon(&self, skipped: bool) {
        self.finish(&self.state(), None, skipped);
        self.prompt.send_replace(true);
    }

    /// Waits until the shell takes a command. Input typed while it starts can be read by a
    /// prompt of its startup files (fnm, nvm), which loses the command; such a prompt runs as a
    /// process of its own, so a busy shell keeps waiting for the user.
    pub(crate) async fn shell_ready(&self) -> Readiness {
        let mut ready = self.ready.subscribe();
        let mut activity = self.activity.subscribe();
        loop {
            let seen = *activity.borrow();
            let waited = tokio::time::timeout(SHELL_QUIET, ready.wait_for(Option::is_some))
                .await
                .ok()
                .and_then(|ready| *ready.ok()?);
            if let Some(ready) = waited {
                return ready;
            }
            {
                let mut state = self.state();
                if *activity.borrow() != seen {
                    continue;
                }
                if !state.busy {
                    return Readiness::Quiet;
                }
                // The question waits on a line that has no end yet.
                if let Some(script) = &mut state.script {
                    let partial = std::mem::take(&mut script.partial);
                    script.line(&partial);
                }
            }
            // The user may take hours to answer; no timer until something happens.
            let _ = activity.wait_for(|count| *count != seen).await;
        }
    }

    pub(crate) async fn finished(&self) -> Finished {
        let mut finished = self.finished.subscribe();
        loop {
            if let Some(finished) = *finished.borrow_and_update() {
                return finished;
            }
            // The sender is in `self`, so this only fails when it cannot matter.
            if finished.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    pub(crate) async fn prompt_returned(&self) {
        let _ = self.prompt.subscribe().wait_for(|back| *back).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(data: &str) -> EventBody {
        EventBody::Output { data: data.into() }
    }

    fn watched() -> (Watch, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&lines);
        let sink: LineSink = Arc::new(move |line| seen.lock().unwrap().push(line.to_owned()));
        (Watch::new(Some("DONE_x:".to_owned()), Some(sink)), lines)
    }

    #[test]
    fn strips_escapes_and_holds_back_open_ones() {
        assert_eq!(strip_controls("\x1b[1;32mok\x1b[0m\x07"), "ok");
        assert_eq!(strip_controls("\x1b]0;title\x07a\x1b]8;;u\x1b\\b"), "ab");
        assert_eq!(strip_controls("\x1b(Bz\x1b7y"), "zy");
        assert_eq!(strip_controls("a\x1b[3"), "a");
        assert_eq!(strip_controls("a\x1b]0;ti"), "a");
        assert_eq!(strip_controls("a\x1b"), "a");
        assert_eq!(strip_controls("a\x1b\u{e9}"), "a\u{e9}");
    }

    #[test]
    fn the_echo_of_the_wrapper_is_neither_output_nor_the_end() {
        let (watch, lines) = watched();
        watch.set_echoed("echo hi; printf 'DONE_x:%s' \"$?\"\r}");
        watch.event(&output("$ echo hi; printf 'DONE_x:%s' \"$?\"\r\n> }\r\n"));
        watch.event(&output("\x1b[32mhi\x1b[0m\r\n10%\r20%\rfn {}\r\nDO"));
        assert_eq!(*watch.finished.borrow(), None);
        watch.event(&output("NE_x:-7\r\n"));
        assert_eq!(watch.finished.borrow().unwrap().exit_code, Some(-7));
        assert_eq!(*lines.lock().unwrap(), ["hi", "10%", "20%", "fn {}"]);
        // A later end does not change the first.
        watch.event(&EventBody::Closed);
        assert_eq!(watch.finished.borrow().unwrap().exit_code, Some(-7));
    }

    #[test]
    fn a_line_that_ends_with_a_cursor_jump_is_a_line() {
        let (watch, lines) = watched();
        watch.event(&output(
            "one\x1b[4;1H\x1b[32mtwo\x1b[0m\x1b[K\x1b[5;1HDONE_x:0\r\n",
        ));
        assert_eq!(watch.finished.borrow().unwrap().exit_code, Some(0));
        assert_eq!(*lines.lock().unwrap(), ["one", "two"]);
    }

    #[test]
    fn the_prompt_is_back_only_once_the_line_editor_reads() {
        let (watch, _) = watched();
        watch.event(&output("$ \x1b[?20"));
        assert_eq!(*watch.ready.borrow(), None);
        watch.event(&output("04h"));
        assert_eq!(*watch.ready.borrow(), Some(Readiness::Ready));
        watch.expect_line_editor();
        watch.event(&output("\x1b[?2004l\r\nDONE_x:0\r\n"));
        watch.event(&output("$ "));
        assert!(!*watch.prompt.borrow());
        watch.event(&output("\x1b[?2004h"));
        assert!(*watch.prompt.borrow());
    }

    #[tokio::test(start_paused = true)]
    async fn a_question_at_startup_is_shown_and_waited_for() {
        let (watch, lines) = watched();
        let watch = Arc::new(watch);
        watch.event(&output("Install node? [y/N] "));
        watch.event(&EventBody::Activity {
            has_running_subprocess: true,
            label: String::new(),
            cols: None,
            rows: None,
        });
        let waiting = tokio::spawn({
            let watch = Arc::clone(&watch);
            async move { watch.shell_ready().await }
        });
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(!waiting.is_finished());
        assert_eq!(*lines.lock().unwrap(), ["Install node? [y/N]"]);
        watch.event(&output("\x1b[?2004h"));
        assert_eq!(waiting.await.unwrap(), Readiness::Ready);
    }
}
