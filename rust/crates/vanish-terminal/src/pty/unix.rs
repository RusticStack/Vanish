use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};
use rustix::termios::{LocalModes, Winsize, tcgetattr, tcsetwinsize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Mutex, mpsc};

use super::{
    OUTPUT_QUEUE, PtyOutput, PtyProcess, PtySignal, PtySpawn, READ_BYTES, Spawned, WriteFuture,
};

/// Output is still read this long after the shell exits, when something it left behind keeps the
/// terminal open.
const DRAIN_AFTER_EXIT: Duration = Duration::from_millis(200);

#[derive(Debug)]
struct UnixPty {
    pid: u32,
    master: OwnedFd,
    input: Arc<Mutex<pty_process::OwnedWritePty>>,
    /// Set once the shell has been reaped, after which its PID may be someone else's.
    reaped: Arc<AtomicBool>,
}

impl PtyProcess for UnixPty {
    fn pid(&self) -> u32 {
        self.pid
    }

    fn write(&self, data: Vec<u8>) -> WriteFuture<'_> {
        Box::pin(async move {
            let mut input = Arc::clone(&self.input).lock_owned().await;
            // Spawned, so a caller that goes away does not leave half of its input written.
            tokio::spawn(async move { input.write_all(&data).await })
                .await
                .map_err(io::Error::other)?
        })
    }

    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let size = Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        Ok(tcsetwinsize(&self.master, size)?)
    }

    fn signal(&self, signal: PtySignal) -> io::Result<()> {
        if self.reaped.load(Ordering::Acquire) {
            return Ok(());
        }
        let signal = match signal {
            PtySignal::Hangup => Signal::HUP,
            PtySignal::Terminate => Signal::TERM,
            PtySignal::Kill => Signal::KILL,
        };
        let pid = i32::try_from(self.pid)
            .ok()
            .and_then(Pid::from_raw)
            .ok_or_else(|| io::Error::other("invalid process id"))?;
        Ok(kill_process(pid, signal)?)
    }

    fn canonical_input(&self) -> Option<bool> {
        let attributes = tcgetattr(&self.master).ok()?;
        Some(attributes.local_modes.contains(LocalModes::ICANON))
    }
}

fn io_error(error: pty_process::Error) -> io::Error {
    match error {
        pty_process::Error::Io(error) => error,
        other => io::Error::other(other.to_string()),
    }
}

pub(super) fn spawn(request: PtySpawn) -> io::Result<Spawned> {
    let (pty, pts) = pty_process::open().map_err(io_error)?;
    pty.resize(pty_process::Size::new(request.rows, request.cols))
        .map_err(io_error)?;
    let master = pty.as_fd().try_clone_to_owned()?;
    let mut child = pty_process::Command::new(&request.program)
        .args(&request.args)
        .env_clear()
        .envs(&request.env)
        .current_dir(&request.cwd)
        .spawn(pts)
        .map_err(io_error)?;
    let pid = child
        .id()
        .ok_or_else(|| io::Error::other("the shell exited before it started"))?;
    let (mut read, write) = pty.into_split();
    let (sender, output) = mpsc::channel(OUTPUT_QUEUE);
    let reaped = Arc::new(AtomicBool::new(false));
    let reaped_by_reader = Arc::clone(&reaped);
    tokio::spawn(async move {
        let mut buffer = vec![0; READ_BYTES];
        let mut status = None;
        let drain = tokio::time::sleep(Duration::MAX);
        tokio::pin!(drain);
        loop {
            tokio::select! {
                read = read.read(&mut buffer) => match read {
                    // EIO once nothing holds the terminal any more.
                    Ok(0) | Err(_) => break,
                    Ok(length) => {
                        let data = buffer[..length].to_vec();
                        let _ = sender.send(PtyOutput::Data(data)).await;
                    }
                },
                exited = child.wait(), if status.is_none() => {
                    reaped_by_reader.store(true, Ordering::Release);
                    status = Some(exited.ok());
                    drain.as_mut().reset(tokio::time::Instant::now() + DRAIN_AFTER_EXIT);
                }
                () = &mut drain, if status.is_some() => break,
            }
        }
        let status = match status {
            Some(status) => status,
            None => child.wait().await.ok(),
        };
        reaped_by_reader.store(true, Ordering::Release);
        let _ = sender
            .send(PtyOutput::Exit {
                code: status.map(|s| s.code().unwrap_or(0)),
                signal: status.map(|s| s.signal().unwrap_or(0)),
            })
            .await;
    });
    Ok(Spawned {
        process: Arc::new(UnixPty {
            pid,
            master,
            input: Arc::new(Mutex::new(write)),
            reaped,
        }),
        output,
    })
}
