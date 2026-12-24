//! The running server of a data folder, found as the app finds it.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use vanish_contracts::Rpc;
use vanish_http::{APP_HEADER, ORCHESTRATION_PROTOCOL};
use vanish_launch::Launch;
use vanish_rpc::{Acks, CallError, Cause, Client, ClientOptions};
use vanish_settings::paths;

use super::Failure;
use super::args::Args;

/// The name this program gives itself at the door.
pub(super) const APP: &str = "vanish-cli";
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

pub(super) trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

pub(super) fn home() -> Result<PathBuf, Failure> {
    std::env::home_dir().ok_or_else(|| Failure::new("This account has no home folder."))
}

pub(super) fn base_dir(args: &Args) -> Result<PathBuf, Failure> {
    let chosen = args.value("base-dir").map(Path::new);
    paths::base_dir(chosen, &home()?, &|name| std::env::var_os(name))
        .map_err(|error| Failure::new(error.to_string()))
}

/// Where a server listens.
pub(super) struct Server {
    /// `http://127.0.0.1:<port>`, or the path of a socket file.
    origin: String,
}

impl Server {
    /// The server of this data folder, if one runs.
    pub(super) fn running(base_dir: &Path) -> Option<Self> {
        let launch = Launch {
            program: PathBuf::new(),
            base_dir: base_dir.to_owned(),
            port: 0,
        };
        launch.running().map(|running| Self {
            origin: running.origin,
        })
    }

    pub(super) fn find(args: &Args) -> Result<Self, Failure> {
        let base_dir = base_dir(args)?;
        Self::running(&base_dir).ok_or_else(|| {
            Failure::new(format!(
                "No running Vanish server uses {}. Start Vanish, then try again.",
                base_dir.display()
            ))
        })
    }

    /// What a request says it is for.
    pub(super) fn host(&self) -> &str {
        self.origin.strip_prefix("http://").unwrap_or("localhost")
    }

    pub(super) fn unreachable(&self, why: &dyn std::fmt::Display) -> Failure {
        Failure::new(format!(
            "Could not reach the Vanish server at {}: {why}",
            self.origin
        ))
    }

    async fn open(&self) -> io::Result<Box<dyn Stream>> {
        if let Some(address) = self.origin.strip_prefix("http://") {
            let stream = TcpStream::connect(address).await?;
            stream.set_nodelay(true)?;
            return Ok(Box::new(stream));
        }
        #[cfg(unix)]
        return Ok(Box::new(
            tokio::net::UnixStream::connect(&self.origin).await?,
        ));
        #[cfg(not(unix))]
        Err(io::ErrorKind::Unsupported.into())
    }

    pub(super) async fn connect(&self) -> Result<Box<dyn Stream>, Failure> {
        self.open().await.map_err(|error| self.unreachable(&error))
    }

    pub(super) async fn rpc(&self) -> Result<Wire, Failure> {
        let url = format!(
            "ws://{}/ws?orchestrationProtocol={ORCHESTRATION_PROTOCOL}",
            self.host()
        );
        let options = ClientOptions {
            headers: vec![(APP_HEADER.to_owned(), APP.to_owned())],
            ..ClientOptions::default()
        };
        let client = Client::connect_over(self.connect().await?, &url, options)
            .await
            .map_err(|error| self.unreachable(&error))?;
        Ok(Wire(client))
    }
}

/// A connection as the apps have one.
pub(super) struct Wire(Client);

/// The server's own words where it gives some.
fn failure<M: Rpc>(error: &CallError) -> Failure {
    let CallError::Failed(causes) = error else {
        return Failure::new(error.to_string());
    };
    let refusal = causes.iter().find_map(|cause| match cause {
        Cause::Fail { error } => vanish_contracts::json::from_str::<M::Error>(error.get()).ok(),
        _ => None,
    });
    Failure::new(refusal.map_or_else(|| error.to_string(), |refusal| refusal.to_string()))
}

fn silent() -> Failure {
    Failure::new("The Vanish server did not answer in time.")
}

fn answer<M: Rpc>(text: &str) -> Result<M::Output, Failure> {
    vanish_contracts::json::from_str(text).map_err(|error| {
        Failure::new(format!(
            "The server sent an answer this program does not know: {error}. Is one of them older?"
        ))
    })
}

impl Wire {
    pub(super) async fn call<M: Rpc>(&self, input: &M::Input) -> Result<M::Output, Failure> {
        let asked = self.0.call(M::METHOD.name(), input);
        let json = tokio::time::timeout(ANSWER_WITHIN, asked)
            .await
            .map_err(|_| silent())?
            .map_err(|error| failure::<M>(&error))?;
        answer::<M>(json.get())
    }

    /// The first thing a stream says for which `wanted` gives something.
    pub(super) async fn first<M: Rpc, T>(
        &self,
        input: &M::Input,
        mut wanted: impl FnMut(M::Output) -> Option<T>,
    ) -> Result<T, Failure> {
        let look = async {
            let mut stream = self
                .0
                .subscribe(M::METHOD.name(), input, Acks::Batched)
                .await
                .map_err(|error| failure::<M>(&error))?;
            while let Some(item) = stream.next().await {
                let item = item.map_err(|error| failure::<M>(&error))?;
                if let Some(found) = wanted(answer::<M>(item.get())?) {
                    return Ok(found);
                }
            }
            Err(silent())
        };
        tokio::time::timeout(ANSWER_WITHIN, look)
            .await
            .map_err(|_| silent())?
    }
}
