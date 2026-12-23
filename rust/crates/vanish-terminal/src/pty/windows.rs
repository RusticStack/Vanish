use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::mpsc as std_mpsc;

use tokio::sync::{Mutex, mpsc};

use super::{
    OUTPUT_QUEUE, PtyOutput, PtyProcess, PtySignal, PtySpawn, READ_BYTES, Spawned, WriteFuture,
};
use crate::process::find_program;
use crate::sys::{self, Console, Process};

const THREAD_STACK: usize = 64 * 1024;

#[derive(Debug)]
struct Shared {
    console: Console,
    process: Process,
}

#[derive(Debug)]
struct WindowsPty {
    shared: Arc<Shared>,
    input: Arc<Mutex<std::fs::File>>,
}

impl PtyProcess for WindowsPty {
    fn pid(&self) -> u32 {
        self.shared.process.pid
    }

    fn write(&self, data: Vec<u8>) -> WriteFuture<'_> {
        Box::pin(async move {
            let mut input = Arc::clone(&self.input).lock_owned().await;
            tokio::task::spawn_blocking(move || input.write_all(&data))
                .await
                .map_err(io::Error::other)?
        })
    }

    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        self.shared.console.resize(cols, rows)
    }

    fn signal(&self, _signal: PtySignal) -> io::Result<()> {
        // Only the shell. The waiter then closes the pseudo console, and Windows ends every
        // program still attached to it, which none of them can refuse. What has left the console
        // (GUI and detached programs) stays, so there is no job object here: it would take those
        // too. A server that dies closes the console the same way.
        self.shared.process.terminate()
    }
}

/// One argument as the C runtime splits it again.
fn quote(argument: &str, line: &mut String) {
    if !line.is_empty() {
        line.push(' ');
    }
    let plain = !argument.is_empty() && !argument.contains([' ', '\t', '"']);
    if plain {
        line.push_str(argument);
        return;
    }
    line.push('"');
    let mut backslashes = 0;
    for c in argument.chars() {
        if c == '\\' {
            backslashes += 1;
        } else {
            if c == '"' {
                // Backslashes before a quote are doubled, and the quote is escaped.
                line.extend(std::iter::repeat_n('\\', backslashes + 1));
            }
            backslashes = 0;
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n('\\', backslashes));
    line.push('"');
}

pub(super) fn spawn(request: PtySpawn) -> io::Result<Spawned> {
    let program = find_program(&request.program, &request.env, &request.cwd).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("File not found: {}", request.program),
        )
    })?;
    let mut command_line = String::new();
    quote(&program.to_string_lossy(), &mut command_line);
    for argument in &request.args {
        quote(argument, &mut command_line);
    }
    let child = sys::spawn_console(
        program.as_os_str(),
        command_line.as_ref(),
        request.cwd.as_os_str(),
        request.env.iter().map(|(k, v)| (k.as_str(), v.as_str())),
        (request.cols, request.rows),
    )?;
    let shared = Arc::new(Shared {
        console: child.console,
        process: child.process,
    });
    let (sender, output) = mpsc::channel(OUTPUT_QUEUE);
    let (exit_sender, exit) = std_mpsc::channel();
    let thread = |name: &str| {
        std::thread::Builder::new()
            .name(name.to_owned())
            .stack_size(THREAD_STACK)
    };
    let reader = thread("pty-read").spawn(move || read(child.output, sender, exit));
    let waiting = Arc::clone(&shared);
    let waiter = thread("pty-wait").spawn(move || {
        let code = waiting.process.wait().ok();
        let _ = exit_sender.send(code);
        // Ends the output stream, after what the console still holds.
        waiting.console.close();
    });
    if let Err(error) = reader.and(waiter) {
        let _ = shared.process.terminate();
        return Err(error);
    }
    Ok(Spawned {
        process: Arc::new(WindowsPty {
            shared,
            input: Arc::new(Mutex::new(child.input)),
        }),
        output,
    })
}

fn read(
    mut pipe: std::fs::File,
    sender: mpsc::Sender<PtyOutput>,
    exit: std_mpsc::Receiver<Option<i32>>,
) {
    let mut buffer = vec![0; READ_BYTES];
    let mut rewriter = InitialClear::default();
    // With no receiver left the pipe is still drained, or closing the console could stall.
    let send = |data: Vec<u8>| {
        if !data.is_empty() {
            let _ = sender.blocking_send(PtyOutput::Data(data));
        }
    };
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(length) => send(rewriter.push(&buffer[..length])),
        }
    }
    send(std::mem::take(&mut rewriter.pending));
    let code = exit.recv().ok().flatten();
    let _ = sender.blocking_send(PtyOutput::Exit { code, signal: None });
}

/// ConPTY starts every terminal with `CSI 2 J`, which erases the rows in place and would wipe the
/// tail of restored history. `CSI 22 J` scrolls them into the scrollback first.
#[derive(Debug, Default)]
struct InitialClear {
    done: bool,
    pending: Vec<u8>,
}

enum Sequence {
    Complete(usize),
    Incomplete,
    Other,
}

const MAX_PENDING_STARTUP: usize = 256;

fn startup_sequence(bytes: &[u8]) -> Sequence {
    match bytes {
        [0x1b] => Sequence::Incomplete,
        [0x1b, b'[', rest @ ..] => match rest.iter().position(|b| !(0x20..=0x3f).contains(b)) {
            Some(at) if (0x40..=0x7e).contains(&rest[at]) => Sequence::Complete(at + 3),
            Some(_) => Sequence::Other,
            None => Sequence::Incomplete,
        },
        [0x1b, b']', rest @ ..] => match rest.iter().position(|&b| b == 0x07 || b == 0x1b) {
            Some(at) if rest[at] == 0x07 => Sequence::Complete(at + 3),
            Some(at) if rest.get(at + 1) == Some(&b'\\') => Sequence::Complete(at + 4),
            Some(at) if at + 1 == rest.len() => Sequence::Incomplete,
            Some(_) => Sequence::Other,
            None => Sequence::Incomplete,
        },
        _ => Sequence::Other,
    }
}

fn enters_alternate_screen(sequence: &[u8]) -> bool {
    sequence
        .strip_prefix(b"\x1b[?")
        .and_then(|rest| rest.strip_suffix(b"h"))
        .is_some_and(|modes| {
            modes
                .split(|&b| b == b';')
                .any(|m| matches!(m, b"47" | b"1047" | b"1049"))
        })
}

impl InitialClear {
    fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        if self.done {
            return chunk.to_vec();
        }
        let mut input = std::mem::take(&mut self.pending);
        input.extend_from_slice(chunk);
        let mut index = 0;
        while index < input.len() {
            match startup_sequence(&input[index..]) {
                Sequence::Complete(length) => {
                    let sequence = &input[index..index + length];
                    if sequence == b"\x1b[2J" {
                        self.done = true;
                        input.splice(index..index + length, *b"\x1b[22J");
                        return input;
                    }
                    if enters_alternate_screen(sequence) {
                        break;
                    }
                    index += length;
                }
                Sequence::Incomplete if input.len() - index <= MAX_PENDING_STARTUP => {
                    self.pending = input.split_off(index);
                    return input;
                }
                _ => break,
            }
        }
        if index < input.len() {
            self.done = true;
        }
        input
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_only_the_first_erase_even_when_split() {
        let mut rewriter = InitialClear::default();
        let mut out = rewriter.push(b"\x1b[?9001h\x1b]0;t\x07\x1b[2");
        out.extend(rewriter.push(b"J\x1b[m\x1b[2J"));
        assert_eq!(out, b"\x1b[?9001h\x1b]0;t\x07\x1b[22J\x1b[m\x1b[2J");
    }

    #[test]
    fn leaves_an_alternate_screen_program_alone() {
        let mut rewriter = InitialClear::default();
        assert_eq!(rewriter.push(b"\x1b[?1049h\x1b[2J"), b"\x1b[?1049h\x1b[2J");
    }

    #[test]
    fn quotes_like_the_c_runtime() {
        let mut line = String::new();
        for argument in ["a b", "plain", "", "say \"hi\"", "C:\\dir with space\\"] {
            quote(argument, &mut line);
        }
        assert_eq!(line, r#""a b" plain "" "say \"hi\"" "C:\dir with space\\""#);
    }
}
