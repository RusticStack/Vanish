//! The adb server's own protocol. A program start for each command would cost 30 to 100 ms on
//! Windows; a connection costs one.
//!
//! Every request names its device. The server is never ended: it belongs to the whole computer.

mod shell;
mod sync;
mod track;
mod wire;

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncReadExt as _;
use tokio::net::TcpStream;
use tokio::sync::Mutex;

use crate::process;

pub(crate) use shell::{Output, Packet, Shell, quoted};
pub(crate) use track::{Listed, Track};

const DEFAULT_PORT: u16 = 5037;
/// A first start looks for USB devices and makes a key.
const START_WITHIN: Duration = Duration::from_secs(20);
/// On a busy computer an emulator that has just started takes more than 20 to open an app.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);
/// No answer that is read as a whole is larger: a picture of a large screen has about 5 MB.
const LARGEST: usize = 64 << 20;

#[derive(Debug, thiserror::Error)]
pub(crate) enum AdbError {
    #[error("adb is not installed")]
    Missing,
    #[error("the adb server does not answer: {0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Refused(String),
    #[error("the adb server answered something unexpected")]
    Protocol,
    #[error("the device did not answer in time")]
    Late,
    #[error("the command ended with {code}: {output}")]
    Exit { code: u8, output: String },
}

#[derive(Debug, Clone)]
pub(crate) struct Adb(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    program: Option<PathBuf>,
    port: u16,
    starting: Mutex<()>,
}

impl Adb {
    pub(crate) fn new(program: Option<PathBuf>, port: Option<u16>) -> Self {
        Self(Arc::new(Inner {
            program,
            port: port.unwrap_or(DEFAULT_PORT),
            starting: Mutex::new(()),
        }))
    }

    /// The server's port, when it is not the usual one.
    pub(crate) fn port(&self) -> Option<u16> {
        Some(self.0.port).filter(|port| *port != DEFAULT_PORT)
    }

    async fn connect(&self) -> io::Result<TcpStream> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, self.0.port));
        let stream = TcpStream::connect(address).await?;
        // Touches are a few bytes each and must not wait for more.
        stream.set_nodelay(true)?;
        Ok(stream)
    }

    /// A connection to the server, which is started when nobody has started it yet.
    async fn link(&self) -> Result<TcpStream, AdbError> {
        match self.connect().await {
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {}
            other => return Ok(other?),
        }
        let _one = self.0.starting.lock().await;
        if let Ok(stream) = self.connect().await {
            return Ok(stream);
        }
        let program = self.0.program.as_ref().ok_or(AdbError::Missing)?;
        let mut command = process::command(program);
        command
            .arg("start-server")
            .env("ANDROID_ADB_SERVER_PORT", self.0.port.to_string());
        // Without pipes: the server would keep them open for as long as it runs.
        let status = tokio::time::timeout(START_WITHIN, command.status())
            .await
            .map_err(|_| AdbError::Late)??;
        tracing::debug!(%status, "started the adb server");
        Ok(self.connect().await?)
    }

    /// Opens a service of a device: its shell, a socket of a program on it.
    pub(crate) async fn open(&self, serial: &str, service: &str) -> Result<TcpStream, AdbError> {
        let opening = async {
            let mut stream = self.link().await?;
            wire::ask(&mut stream, &format!("host:transport:{serial}")).await?;
            wire::ask(&mut stream, service).await?;
            Ok(stream)
        };
        within(ANSWER_WITHIN, opening).await
    }

    /// The devices now and after each change.
    pub(crate) async fn track(&self) -> Result<Track, AdbError> {
        let opening = async {
            let mut stream = self.link().await?;
            wire::ask(&mut stream, "host:track-devices-l").await?;
            Ok(Track::new(stream))
        };
        within(START_WITHIN + ANSWER_WITHIN, opening).await
    }

    pub(crate) async fn shell(&self, serial: &str, command: &str) -> Result<Shell, AdbError> {
        let stream = self
            .open(serial, &format!("shell,v2,raw:{command}"))
            .await?;
        Ok(Shell::new(stream))
    }

    /// Runs a command to its end.
    pub(crate) async fn run(&self, serial: &str, command: &str) -> Result<Output, AdbError> {
        self.run_within(serial, command, ANSWER_WITHIN).await
    }

    pub(crate) async fn run_within(
        &self,
        serial: &str,
        command: &str,
        time: Duration,
    ) -> Result<Output, AdbError> {
        within(time, async {
            self.shell(serial, command).await?.output(LARGEST).await
        })
        .await
    }

    /// Runs a command that must succeed and gives back what it wrote.
    pub(crate) async fn text(&self, serial: &str, command: &str) -> Result<String, AdbError> {
        self.run(serial, command).await?.success()
    }

    /// Runs a command without the shell's packets: what it writes, byte for byte. `uiautomator`
    /// writes its tree only here.
    pub(crate) async fn exec(&self, serial: &str, command: &str) -> Result<Vec<u8>, AdbError> {
        within(ANSWER_WITHIN, async {
            let stream = self.open(serial, &format!("exec:{command}")).await?;
            let mut all = Vec::new();
            stream.take(LARGEST as u64).read_to_end(&mut all).await?;
            Ok(all)
        })
        .await
    }

    pub(crate) async fn push(
        &self,
        serial: &str,
        content: &[u8],
        path: &str,
    ) -> Result<(), AdbError> {
        let pushing = async {
            let mut stream = self.open(serial, "sync:").await?;
            sync::send(&mut stream, content, path).await
        };
        within(ANSWER_WITHIN, pushing).await
    }

    /// Installs an app from a file of this computer. Its data stays when it is there already.
    pub(crate) async fn install(
        &self,
        serial: &str,
        apk: &std::path::Path,
        time: Duration,
    ) -> Result<(), AdbError> {
        let installing = async {
            let mut file = tokio::fs::File::open(apk).await?;
            let size = file.metadata().await?.len();
            let service = format!("exec:cmd package install -r -t -S {size}");
            let mut stream = self.open(serial, &service).await?;
            // A device that refuses closes its end before it has read everything.
            let sent = tokio::io::copy(&mut file, &mut stream).await;
            let mut answer = Vec::new();
            (&mut stream)
                .take(64 << 10)
                .read_to_end(&mut answer)
                .await?;
            let answer = String::from_utf8_lossy(&answer).trim().to_owned();
            if answer.starts_with("Success") {
                return Ok(());
            }
            if answer.is_empty() {
                sent?;
            }
            Err(AdbError::Exit {
                code: 1,
                output: answer,
            })
        };
        within(time, installing).await
    }

    /// A command for the console of an emulator, which asks for a password that adb reads.
    pub(crate) async fn console(&self, serial: &str, words: &[&str]) -> Result<String, AdbError> {
        let program = self.0.program.as_ref().ok_or(AdbError::Missing)?;
        let mut command = process::command(program);
        command
            .args(["-s", serial, "emu"])
            .args(words)
            .env("ANDROID_ADB_SERVER_PORT", self.0.port.to_string());
        let answer = process::output(command, ANSWER_WITHIN)
            .await
            .map_err(|error| AdbError::Refused(error.to_string()))?;
        // adb itself ends with 0 when the console refuses.
        if let Some(line) = answer.lines().find(|line| line.starts_with("KO")) {
            return Err(AdbError::Refused(line.to_owned()));
        }
        Ok(answer)
    }
}

async fn within<T>(
    time: Duration,
    work: impl Future<Output = Result<T, AdbError>>,
) -> Result<T, AdbError> {
    tokio::time::timeout(time, work)
        .await
        .map_err(|_| AdbError::Late)?
}
