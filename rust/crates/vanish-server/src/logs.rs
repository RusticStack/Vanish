//! The server's log: plain lines in `server.log`, a few files of limited size, and on standard
//! error when somebody started the server in a terminal.

use std::fs::{File, OpenOptions};
use std::io::{self, IsTerminal as _, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::{Layer as _, SubscriberExt as _};
use tracing_subscriber::util::SubscriberInitExt as _;
use vanish_settings::paths::{SERVER_LOG, old_server_log};

const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Older files beside the one being written.
const OLD_FILES: usize = 3;
/// The same panic is written again only after this long.
const SAY_AGAIN: Duration = Duration::from_secs(24 * 60 * 60);
/// Such as `debug`, or `info,vanish_core=trace`.
const LEVEL_ENV: &str = "VANISH_LOG";

#[derive(Debug)]
struct Open {
    file: File,
    bytes: u64,
}

#[derive(Debug)]
struct RollingFile {
    path: PathBuf,
    max_bytes: u64,
    open: Mutex<Open>,
}

fn open(path: &Path, truncate: bool) -> io::Result<Open> {
    let mut options = OpenOptions::new();
    options.create(true);
    if truncate {
        options.write(true).truncate(true);
    } else {
        options.append(true);
    }
    let file = options.open(path)?;
    let bytes = file.metadata()?.len();
    Ok(Open { file, bytes })
}

impl RollingFile {
    fn new(path: PathBuf, max_bytes: u64) -> io::Result<Self> {
        let open = Mutex::new(open(&path, false)?);
        Ok(Self {
            path,
            max_bytes,
            open,
        })
    }

    fn old(&self, number: usize) -> PathBuf {
        self.path.with_file_name(old_server_log(number))
    }

    fn roll(&self) -> io::Result<Open> {
        for number in (1..OLD_FILES).rev() {
            let _ = std::fs::rename(self.old(number), self.old(number + 1));
        }
        let moved = std::fs::rename(&self.path, self.old(1)).is_ok();
        // A file somebody else holds open is started over instead, to keep the limit.
        open(&self.path, !moved)
    }

    fn append(&self, line: &[u8]) -> io::Result<()> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if open.bytes > 0 && open.bytes + line.len() as u64 > self.max_bytes {
            *open = self.roll()?;
        }
        open.file.write_all(line)?;
        open.bytes += line.len() as u64;
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct Log(Arc<RollingFile>);

impl Write for Log {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        self.0.append(line)?;
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

/// Starts the log of this process. A second call changes nothing.
pub(crate) fn start(folder: &Path) -> io::Result<()> {
    let log = Log(Arc::new(RollingFile::new(
        folder.join(SERVER_LOG),
        MAX_BYTES,
    )?));
    let levels = std::env::var(LEVEL_ENV)
        .ok()
        .and_then(|levels| levels.parse::<Targets>().ok())
        .unwrap_or_else(|| Targets::new().with_default(LevelFilter::INFO))
        // Below this they write the codes and addresses of sign-ins.
        .with_target("rmcp", LevelFilter::INFO)
        .with_target("oauth2", LevelFilter::INFO);
    let file = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(log);
    let terminal = io::stderr().is_terminal().then(|| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(io::stderr)
    });
    let started = tracing_subscriber::registry()
        .with(file.and_then(terminal).with_filter(levels))
        .try_init()
        .is_ok();
    if started {
        let before = std::panic::take_hook();
        let last = Mutex::new((String::new(), None::<Instant>));
        std::panic::set_hook(Box::new(move |info| {
            let text = info.to_string();
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            // A part that is started again may panic at the same place for days.
            let is_old = last.0 == text && last.1.is_some_and(|at| at.elapsed() < SAY_AGAIN);
            if !is_old {
                tracing::error!(target: "vanish_server", "panic: {text}");
                *last = (text, Some(Instant::now()));
            }
            drop(last);
            before(info);
        }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_few_files_of_limited_size() {
        let folder = tempfile::tempdir().unwrap();
        let log = RollingFile::new(folder.path().join(SERVER_LOG), 100).unwrap();
        for number in 0..60 {
            log.append(format!("line {number:04} ........\n").as_bytes())
                .unwrap();
        }
        let mut names: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap())
            .inspect(|entry| assert!(entry.metadata().unwrap().len() <= 100))
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["server.1.log", "server.2.log", "server.3.log", "server.log"]
        );
        let last = std::fs::read_to_string(folder.path().join("server.log")).unwrap();
        assert!(last.ends_with("line 0059 ........\n"));
    }
}
