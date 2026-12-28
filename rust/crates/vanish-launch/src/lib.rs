//! Finds the server of a data folder, or starts one that outlives the app.
//!
//! The server holds a lock in its data folder for as long as it runs and writes where it listens
//! beside it, so there is never a second one for a folder, whoever starts them at the same time.
//! Everything here blocks: call it off the UI thread.

mod power;
pub mod service;

use std::fs::{File, TryLockError};
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;

pub use power::saves_power;
use service::Service;

/// Where clients on other devices look for a server.
pub const PORT: u16 = 8264;
/// A cold start on a busy disk; the usual one takes well under a second.
const READY_WITHIN: Duration = Duration::from_secs(60);
/// It gives its background work two seconds and then closes the database.
const ENDED_WITHIN: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(40);
/// So long may the service of this computer take until its server has the folder.
const SERVICE_WITHIN: Duration = Duration::from_secs(15);
/// Windows ignores a call while it still takes the last run of a task for a running one.
const CALL_SERVICE_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("The Vanish server is missing: {0}")]
    Missing(PathBuf),
    #[error("The Vanish server could not be started: {0}")]
    Start(io::Error),
    #[error("The data folder {folder} cannot be used: {source}")]
    Folder { folder: PathBuf, source: io::Error },
    /// What the server said before it ended.
    #[error("{0}")]
    Ended(String),
    #[error("The Vanish server did not answer within {} seconds.", READY_WITHIN.as_secs())]
    Silent,
}

/// A running server, as it describes itself.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Running {
    pub pid: u32,
    /// `http://127.0.0.1:<port>`
    pub origin: String,
    #[serde(default)]
    pub server_version: Option<String>,
}

impl Running {
    /// The address a client connects to.
    #[must_use]
    pub fn url(&self) -> String {
        self.origin.replacen("http", "ws", 1)
    }

    /// Whether somebody listens where the record says.
    #[must_use]
    pub fn answers(&self) -> bool {
        let address = self.origin.strip_prefix("http://");
        // Windows tries a refused address of its own again for two seconds.
        address
            .and_then(|address| address.parse().ok())
            .is_some_and(|address| {
                TcpStream::connect_timeout(&address, Duration::from_millis(300)).is_ok()
            })
    }
}

/// The server program and the data folder it serves.
#[derive(Debug, Clone)]
pub struct Launch {
    pub program: PathBuf,
    /// `VANISH_HOME`, or `.vanish` in the home folder.
    pub base_dir: PathBuf,
    /// Any free port is taken when another program has this one.
    pub port: u16,
}

impl Launch {
    fn state_dir(&self) -> PathBuf {
        self.base_dir.join("userdata")
    }

    /// The server as a part of this computer, if its person wants that.
    #[must_use]
    pub fn service(&self) -> Service<'_> {
        Service(self)
    }

    /// The server of this folder, if one runs and is ready.
    #[must_use]
    pub fn running(&self) -> Option<Running> {
        let state = self.state_dir();
        if !held(&state).unwrap_or(false) {
            return None;
        }
        read_runtime(&state)
    }

    /// The running server, or a new one once it is ready. The process is given back too, for
    /// whoever has to notice that it ended. Where the server is a service of this computer, the
    /// service starts it, because it also comes back after a crash then.
    ///
    /// # Errors
    /// If there is no server and none can be started.
    pub fn ensure(&self) -> Result<(Running, Option<Child>), LaunchError> {
        let started = Instant::now();
        let deadline = started + READY_WITHIN;
        let state = self.state_dir();
        let mut port = self.port;
        let mut child: Option<Child> = None;
        let mut service = self.service().is_chosen().then(ServiceCalls::default);
        loop {
            let taken = held(&state).map_err(|source| LaunchError::Folder {
                folder: self.base_dir.clone(),
                source,
            })?;
            // After a crash the record is the old one's until the new server has written its own.
            if taken && let Some(running) = read_runtime(&state).filter(Running::answers) {
                // The one started here lost to another that was started at the same moment.
                let own = child.filter(|child| child.id() == running.pid);
                return Ok((running, own));
            }
            let elapsed = started.elapsed();
            if started + elapsed > deadline {
                return Err(LaunchError::Silent);
            }
            let ended = match &mut child {
                Some(child) => child.try_wait().map_err(LaunchError::Start)?.is_some(),
                None => false,
            };
            // While another process holds the folder it is starting or ending.
            if !taken && ended {
                if port == 0 || is_free(port) {
                    return Err(LaunchError::Ended(self.last_words()));
                }
                port = 0;
                child = None;
            }
            if !taken && child.is_none() {
                if service
                    .as_mut()
                    .is_some_and(|calls| calls.wait_on(self.service()))
                {
                    std::thread::sleep(ensure_poll_delay(elapsed));
                    continue;
                }
                service = None;
                child = Some(self.spawn(port, false)?);
            }
            std::thread::sleep(ensure_poll_delay(elapsed));
        }
    }

    /// Ends the server in order, as Ctrl+C would, and waits until the folder is free. True when
    /// no server runs any more; false when it does not know the request or takes too long. One
    /// that is still starting is asked as soon as it says where it listens.
    #[must_use]
    pub fn stop(&self) -> bool {
        let mut deadline = Instant::now() + ENDED_WITHIN;
        let mut asked = false;
        while self.is_held() {
            if Instant::now() > deadline {
                return false;
            }
            if !asked && let Some(running) = self.running().filter(Running::answers) {
                if ask_to_stop(&running, "").is_err() {
                    return !self.is_held();
                }
                asked = true;
                deadline = Instant::now() + ENDED_WITHIN;
            }
            std::thread::sleep(LOOK_EVERY);
        }
        true
    }

    /// Whether a server has this folder: also one that starts, ends, or is too busy to answer.
    #[must_use]
    pub fn is_held(&self) -> bool {
        held(&self.state_dir()).unwrap_or(true)
    }

    /// Asks the server to end as soon as no agent works, which may be hours later. True when it
    /// will, or when there is none; one that does not answer is asked again for a while. Whoever
    /// wants the new one after an update calls [`Self::ensure`] once it is gone.
    #[must_use]
    pub fn stop_when_idle(&self) -> bool {
        let deadline = Instant::now() + ENDED_WITHIN;
        while self.is_held() {
            let running = self.running();
            if running.is_some_and(|running| ask_to_stop(&running, "?when=idle").is_ok()) {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(LOOK_EVERY);
        }
        true
    }

    fn words_path(&self) -> PathBuf {
        self.state_dir().join("logs").join("start.log")
    }

    fn last_words(&self) -> String {
        let text = std::fs::read(self.words_path()).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        match text.trim() {
            "" => "The Vanish server ended as it started and did not say why.".to_owned(),
            text => text.chars().take(600).collect(),
        }
    }

    fn spawn(&self, port: u16, is_service: bool) -> Result<Child, LaunchError> {
        if !self.program.is_file() {
            return Err(LaunchError::Missing(self.program.clone()));
        }
        let folder = |source| LaunchError::Folder {
            folder: self.base_dir.clone(),
            source,
        };
        let words = self.words_path();
        std::fs::create_dir_all(words.parent().unwrap_or(&self.base_dir)).map_err(folder)?;
        // A file and not a pipe: writing to a pipe whose reader is gone would end the server.
        let words = File::create(words).map_err(folder)?;
        let mut command = Command::new(&self.program);
        command
            .args(["serve", "--port", &port.to_string(), "--base-dir"])
            .arg(&self.base_dir)
            .args(is_service.then_some("--service"))
            // Not the app's folder, which an update has to replace.
            .current_dir(&self.base_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(words);
        apart(&mut command);
        command.spawn().map_err(LaunchError::Start)
    }
}

/// The calls for a server of the service.
#[derive(Default)]
struct ServiceCalls {
    first: Option<Instant>,
    last: Option<Instant>,
}

impl ServiceCalls {
    /// Calls it when it is time. False once waiting for it makes no sense any more.
    fn wait_on(&mut self, service: Service<'_>) -> bool {
        if self.first.get_or_insert_with(Instant::now).elapsed() > SERVICE_WITHIN {
            return false;
        }
        if self
            .last
            .is_some_and(|last| last.elapsed() < CALL_SERVICE_EVERY)
        {
            return true;
        }
        self.last = Some(Instant::now());
        service.start().is_ok()
    }
}

fn read_runtime(state_dir: &Path) -> Option<Running> {
    let text = std::fs::read_to_string(state_dir.join("server-runtime.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// Polls frequently while a server usually starts, then backs off to [`LOOK_EVERY`].
fn ensure_poll_delay(elapsed: Duration) -> Duration {
    if elapsed < Duration::from_millis(100) {
        Duration::from_millis(5)
    } else if elapsed < Duration::from_secs(1) {
        Duration::from_millis(10)
    } else {
        LOOK_EVERY
    }
}

fn is_free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

fn ask_to_stop(server: &Running, when: &str) -> io::Result<()> {
    let refused = || io::Error::other("the server does not stop on request");
    let address = server.origin.strip_prefix("http://").ok_or_else(refused)?;
    let mut stream = TcpStream::connect(address)?;
    stream.set_read_timeout(Some(ENDED_WITHIN))?;
    let request = format!(
        "POST /api/shutdown{when} HTTP/1.1\r\nhost: {address}\r\nx-vanish-app: desktop\r\n\
         content-length: 0\r\nconnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes())?;
    let mut answer = [0; 12];
    stream.read_exact(&mut answer)?;
    if answer == *b"HTTP/1.1 202" {
        Ok(())
    } else {
        Err(refused())
    }
}

/// A console without a window: programs the server starts share it and open none either.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Lets the server outlive the app and the terminal the app was started from.
#[cfg(windows)]
fn apart(command: &mut Command) {
    use std::os::windows::process::CommandExt as _;

    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    keep_output();
}

/// Windows gives a child every handle that can be inherited, named or not. With the app's own
/// output in the server's hands, whoever reads that output would wait for the server to end.
#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "std turns inheriting off for all handles, also for the file that gets the server's stderr"
)]
fn keep_output() {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};

    for handle in [
        io::stdin().as_raw_handle(),
        io::stdout().as_raw_handle(),
        io::stderr().as_raw_handle(),
    ] {
        // SAFETY: the call only changes a flag of a handle this process owns. A windowed app has
        // none of the three; the call then fails and nothing needs to change.
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
}

#[cfg(unix)]
fn apart(command: &mut Command) {
    use std::os::unix::process::CommandExt as _;

    command.process_group(0);
}

/// Whether a server holds the lock of the folder, `OwnerLock` of vanish-db.
fn held(state_dir: &Path) -> io::Result<bool> {
    let path = if cfg!(windows) {
        state_dir.join("server-owner.lock")
    } else {
        state_dir.to_path_buf()
    };
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    match file.try_lock_shared() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn launch(program: &str) -> (tempfile::TempDir, Launch) {
        let folder = tempfile::tempdir().unwrap();
        let launch = Launch {
            program: program.into(),
            base_dir: folder.path().join("data"),
            port: 0,
        };
        (folder, launch)
    }

    #[test]
    fn a_record_without_a_lock_is_a_server_that_is_gone() {
        let (_folder, launch) = launch("none");
        let state = launch.state_dir();
        std::fs::create_dir_all(&state).unwrap();
        let record =
            r#"{"version":1,"pid":4,"port":9,"origin":"http://127.0.0.1:9","startedAt":""}"#;
        std::fs::write(state.join("server-runtime.json"), record).unwrap();
        std::fs::write(state.join("server-owner.lock"), "").unwrap();
        assert_eq!(launch.running(), None);
        let lock = if cfg!(windows) {
            File::open(state.join("server-owner.lock")).unwrap()
        } else {
            File::open(&state).unwrap()
        };
        lock.try_lock().unwrap();
        assert_eq!(launch.running().unwrap().url(), "ws://127.0.0.1:9");
    }

    /// Has the folder as a server does, beside the record of one that crashed.
    fn taken(state: &Path) -> File {
        std::fs::create_dir_all(state).unwrap();
        let owned = if cfg!(windows) {
            File::create(state.join("server-owner.lock")).unwrap()
        } else {
            File::open(state).unwrap()
        };
        owned.lock().unwrap();
        record(state, 1);
        owned
    }

    fn record(state: &Path, port: u16) {
        let text = format!(r#"{{"pid":4,"origin":"http://127.0.0.1:{port}"}}"#);
        std::fs::write(state.join("server-runtime.json"), text).unwrap();
    }

    #[test]
    fn only_a_listening_owner_can_supply_the_starting_address() {
        let (_folder, launch) = launch("none");
        let state = launch.state_dir();
        let owned = taken(&state);
        record(&state, 0);
        assert!(!launch.running().unwrap().answers());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        record(&state, listener.local_addr().unwrap().port());
        assert!(launch.running().unwrap().answers());
        drop(owned);
        assert!(launch.running().is_none());
    }

    fn listens_later(state: &Path) -> TcpListener {
        std::thread::sleep(Duration::from_millis(500));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        record(state, listener.local_addr().unwrap().port());
        listener
    }

    /// Its agents may be at work, so an update must neither take it for gone nor cut them off.
    #[test]
    fn a_server_that_does_not_answer_is_still_asked_to_end_when_idle() {
        let (_folder, launch) = launch("none");
        let state = launch.state_dir();
        let owned = taken(&state);
        let asked = std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let (mut stream, _) = listens_later(&state).accept().unwrap();
                let mut asked = [0; 28];
                stream.read_exact(&mut asked).unwrap();
                stream.write_all(b"HTTP/1.1 202 Accepted\r\n\r\n").unwrap();
                asked
            });
            assert!(launch.stop_when_idle());
            server.join().unwrap()
        });
        assert_eq!(&asked, b"POST /api/shutdown?when=idle");
        assert!(launch.is_held(), "it goes on until they are done");
        drop(owned);
        assert!(!launch.is_held());
        assert!(launch.stop_when_idle(), "there is none left to ask");
    }

    /// A server that has the folder but does not listen yet, and then ends when asked.
    #[test]
    fn a_server_that_is_still_starting_is_stopped_too() {
        let (_folder, launch) = launch("none");
        let state = launch.state_dir();
        let owned = taken(&state);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let listener = listens_later(&state);
                for stream in listener.incoming() {
                    let mut stream = stream.unwrap();
                    let mut asked = [0; 14];
                    if stream.read_exact(&mut asked).is_ok() && asked == *b"POST /api/shut" {
                        stream.write_all(b"HTTP/1.1 202 Accepted\r\n\r\n").unwrap();
                        break;
                    }
                }
                drop(owned);
            });
            assert!(launch.stop());
        });
    }

    #[test]
    fn a_missing_program_is_said() {
        let (_folder, launch) = launch("nowhere/vanish");
        assert!(matches!(launch.ensure(), Err(LaunchError::Missing(_))));
    }

    /// Ends what a test started, whatever happened to the test.
    struct Ends(Option<Child>);

    impl Drop for Ends {
        fn drop(&mut self) {
            if let Some(child) = &mut self.0 {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    /// With the real server:
    /// `VANISH_REPLAY=1 VANISH_SERVER_BIN=…/vanish cargo test -p vanish-launch -- --ignored`.
    #[test]
    #[ignore = "needs a built server"]
    fn two_at_once_find_the_same_server() {
        let replay = std::env::var("VANISH_REPLAY");
        assert_eq!(
            replay.as_deref(),
            Ok("1"),
            "without it the server uses the accounts of whoever runs this"
        );
        let program = std::env::var("VANISH_SERVER_BIN").unwrap();
        let (_folder, launch) = launch(&program);
        let started = Instant::now();
        let ensure = || {
            launch
                .ensure()
                .map(|(running, child)| (running, Ends(child)))
        };
        let (one, two) = std::thread::scope(|scope| {
            let other = scope.spawn(ensure);
            (ensure(), other.join().unwrap())
        });
        println!("ready after {:?}", started.elapsed());
        let ((one, first), (two, second)) = (one.unwrap(), two.unwrap());
        assert_eq!(one, two);
        assert!(
            first.0.is_some() != second.0.is_some(),
            "one of them started it"
        );
        let (again, child) = launch.ensure().unwrap();
        assert_eq!(again, one);
        assert!(child.is_none(), "found, not started");
        let asked = Instant::now();
        assert!(launch.stop(), "ends when asked");
        println!("ended after {:?}", asked.elapsed());
        assert_eq!(launch.running(), None);
    }
}
