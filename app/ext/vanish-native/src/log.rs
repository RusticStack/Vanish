//! The local log: panics with their place and backtrace, one line per start and normal
//! end, and whether the last run ended normally. A small file on this computer; nothing
//! in it is sent anywhere, and no chat text goes into it.

use std::backtrace::Backtrace;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const APP_ID: &str = "dev.rusticstack.vanish";
const LOG: &str = "vanish.log";
const OLD_LOG: &str = "vanish.old.log";
const SESSION: &str = "session.lock";
/// The log moves aside beyond this, so both files together stay under half a megabyte.
const MAX_BYTES: u64 = 256 * 1024;
const MAX_MESSAGE: usize = 300;
const MAX_BACKTRACE: usize = 16 * 1024;

/// The runner `nsh test` builds for the app: its runs are not runs of Vanish.
pub(crate) fn headless_test() -> bool {
    std::env::current_exe().is_ok_and(|exe| {
        exe.file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| stem.starts_with("nsh-app-") && stem.ends_with("-test"))
    })
}

/// Where the log goes: `VANISH_LOG_DIR`, else the user's local data folder, and
/// nowhere in a headless test.
pub fn default_dir() -> Option<PathBuf> {
    let set = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = set("VANISH_LOG_DIR") {
        return Some(dir);
    }
    if headless_test() {
        return None;
    }
    if cfg!(windows) {
        return set("LOCALAPPDATA").map(|base| base.join(APP_ID).join("logs"));
    }
    set("XDG_STATE_HOME")
        .or_else(|| set("HOME").map(|home| home.join(".local").join("state")))
        .map(|base| base.join(APP_ID))
}

pub fn log_path(dir: &Path) -> PathBuf {
    dir.join(LOG)
}

/// Appends one entry under the time it was written.
pub fn append(dir: &Path, entry: &str) -> io::Result<()> {
    // One writer at a time, so a panic on another thread cannot interleave with a line.
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    fs::create_dir_all(dir)?;
    let path = dir.join(LOG);
    if fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_BYTES) {
        fs::rename(&path, dir.join(OLD_LOG))?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "{} {entry}", timestamp(SystemTime::now()))
}

/// The newest lines of the log, oldest first.
pub fn recent(dir: &Path, count: usize) -> io::Result<Vec<String>> {
    let text = match fs::read(dir.join(LOG)) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let lines: Vec<&str> = text.lines().collect();
    Ok(lines[lines.len().saturating_sub(count)..]
        .iter()
        .map(|line| (*line).to_owned())
        .collect())
}

/// A run of the app, from its start to its normal end. The file stays locked while
/// this value lives, which is how a second instance tells that it is not a new run.
pub struct Session {
    marker: File,
}

impl Session {
    /// Starts a run; the flag says whether the run before it ended without
    /// [`Session::end`]. `None` while another instance holds the session.
    pub fn start(dir: &Path) -> io::Result<Option<(Self, bool)>> {
        fs::create_dir_all(dir)?;
        let mut marker = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(dir.join(SESSION))?;
        match marker.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        let mut before = String::new();
        marker.read_to_string(&mut before)?;
        let mut session = Session { marker };
        session.write("running")?;
        Ok(Some((session, before.starts_with("running"))))
    }

    /// Records a normal end.
    pub fn end(&mut self) -> io::Result<()> {
        self.write("ended")
    }

    fn write(&mut self, state: &str) -> io::Result<()> {
        self.marker.set_len(0)?;
        self.marker.seek(SeekFrom::Start(0))?;
        self.marker.write_all(state.as_bytes())?;
        self.marker.sync_data()
    }
}

/// Writes every panic of the process to the log, then does what happened before.
pub fn install_panic_hook() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let Some(dir) = default_dir() {
                let message = info
                    .payload()
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("(no message)");
                let place = info.location().map_or_else(
                    || "an unknown place".to_owned(),
                    |at| format!("{}:{}:{}", at.file(), at.line(), at.column()),
                );
                let trace = Backtrace::force_capture().to_string();
                let entry = panic_entry(message, &place, &trace);
                // The process may be going down: a log that cannot be written is left unwritten.
                let _ = append(&dir, &entry);
            }
            before(info);
        }));
    });
}

fn panic_entry(message: &str, place: &str, trace: &str) -> String {
    format!(
        "panic at {place}: {}\n{}",
        redact(message),
        clip(trace, MAX_BACKTRACE)
    )
}

/// A panic message can quote the data it failed on, so what is quoted is left out.
fn redact(message: &str) -> String {
    let mut out = String::new();
    let mut quote = None;
    for c in message.chars() {
        match quote {
            Some(open) if c == open => {
                out.push('…');
                out.push(c);
                quote = None;
            }
            Some(_) => {}
            None => {
                out.push(if c.is_control() { ' ' } else { c });
                if c == '"' || c == '`' {
                    quote = Some(c);
                }
            }
        }
    }
    if quote.is_some() {
        out.push('…');
    }
    clip(&out, MAX_MESSAGE).to_owned()
}

fn clip(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// `2026-12-23T19:26:00.250Z`.
fn timestamp(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = since.as_secs();
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Days since 1970 to a calendar date (H. Hinnant's civil_from_days).
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60,
        since.subsec_millis()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vanish-log-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_run_that_never_ends_is_reported_at_the_next_start() {
        let dir = folder("session");
        let (first, unclean) = Session::start(&dir).unwrap().unwrap();
        assert!(!unclean);
        drop(first);
        let (mut second, unclean) = Session::start(&dir).unwrap().unwrap();
        assert!(unclean, "the first run had no end");
        second.end().unwrap();
        drop(second);
        let (_third, unclean) = Session::start(&dir).unwrap().unwrap();
        assert!(!unclean);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_second_instance_is_not_a_new_run() {
        let dir = folder("instance");
        let first = Session::start(&dir).unwrap().unwrap();
        assert!(Session::start(&dir).unwrap().is_none());
        drop(first);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quoted_data_stays_out_of_the_log() {
        let message = "byte index 1 is not a char boundary; it is inside 'é' of `my secret chat`";
        assert!(!redact(message).contains("secret"));
        assert_eq!(
            redact("value: Note { text: \"private\" }"),
            "value: Note { text: \"…\" }"
        );
        assert_eq!(redact("open \"never closed"), "open \"…");
        assert!(redact(&"x".repeat(5000)).len() <= MAX_MESSAGE);
    }

    #[test]
    fn a_full_log_moves_aside() {
        let dir = folder("rotate");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(LOG), vec![b'a'; MAX_BYTES as usize + 1]).unwrap();
        append(&dir, "start").unwrap();
        assert!(dir.join(OLD_LOG).exists());
        assert_eq!(recent(&dir, 10).unwrap().len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn times_are_utc_calendar_dates() {
        let at = |millis| timestamp(UNIX_EPOCH + Duration::from_millis(millis));
        assert_eq!(at(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(at(951_827_696_007), "2000-02-29T12:34:56.007Z");
        assert_eq!(at(1_798_027_200_000), "2026-12-23T12:00:00.000Z");
    }
}
