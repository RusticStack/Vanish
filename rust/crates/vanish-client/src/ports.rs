//! Dev servers of another computer, opened here: `localhost:<port>` of this computer leads to the
//! same port there. A port is opened by a click and stays until it is closed, its server is removed
//! or the app ends.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::rc::Rc;

use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

use crate::core::{Core, Task};
use crate::http::{self, HttpError};
use crate::{CommandError, ServerKey};

/// A port of a server's computer that is open here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardedPort {
    pub server: ServerKey,
    /// The port there.
    pub port: u16,
    /// The port here: the same one, unless another program has it.
    pub local_port: u16,
}

pub(crate) struct Forward {
    port: u16,
    local_port: u16,
    _listening: Task,
}

/// Listens where `localhost` leads, which is one address or two.
async fn listen(port: u16) -> io::Result<(u16, TcpListener, Option<TcpListener>)> {
    let v4 = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await?;
    let port = v4.local_addr()?.port();
    match TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port))).await {
        Ok(v6) => Ok((port, v4, Some(v6))),
        // A browser would find the other program first.
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => Err(error),
        Err(_) => Ok((port, v4, None)),
    }
}

async fn listen_near(port: u16) -> io::Result<(u16, TcpListener, Option<TcpListener>)> {
    match listen(port).await {
        // Taken, or one of the ports only an administrator may open.
        Err(_) => listen(0).await,
        listening => listening,
    }
}

async fn accept(v4: &TcpListener, v6: Option<&TcpListener>) -> io::Result<TcpStream> {
    let (stream, _) = match v6 {
        Some(v6) => tokio::select! {
            accepted = v4.accept() => accepted?,
            accepted = v6.accept() => accepted?,
        },
        None => v4.accept().await?,
    };
    Ok(stream)
}

async fn connect(core: &Core, key: &ServerKey, port: u16) -> Result<Upgraded, HttpError> {
    let target = core.with(|state| Some(state.servers.get(key)?.target.clone()));
    let target = target.ok_or(HttpError::Address)?;
    http::upgrade(&target, &format!("/api/ports/{port}"), "vanish-port").await
}

/// Leads every connection there. Each has a connection of its own to the server.
async fn serve(
    core: Rc<Core>,
    key: ServerKey,
    port: u16,
    v4: TcpListener,
    v6: Option<TcpListener>,
) {
    let mut open = JoinSet::new();
    loop {
        tokio::select! {
            accepted = accept(&v4, v6.as_ref()) => {
                let Ok(stream) = accepted else { return };
                let (core, key) = (core.clone(), key.clone());
                open.spawn_local(async move {
                    // The browser says when it gets no answer.
                    if let Ok(there) = connect(&core, &key, port).await {
                        let (mut here, mut there) = (stream, TokioIo::new(there));
                        let _ = tokio::io::copy_bidirectional(&mut here, &mut there).await;
                    }
                });
            }
            Some(_) = open.join_next() => {}
        }
    }
}

fn refused(message: String) -> CommandError {
    CommandError::Refused { tag: None, message }
}

fn known(core: &Core, key: &ServerKey, port: u16) -> Option<ForwardedPort> {
    core.with(|state| {
        let forward = state
            .servers
            .get(key)?
            .forwards
            .iter()
            .find(|held| held.port == port)?;
        Some(ForwardedPort {
            server: key.clone(),
            port,
            local_port: forward.local_port,
        })
    })
}

pub(crate) async fn open(
    core: Rc<Core>,
    key: ServerKey,
    port: u16,
) -> Result<ForwardedPort, CommandError> {
    if let Some(open) = known(&core, &key, port) {
        return Ok(open);
    }
    connect(&core, &key, port)
        .await
        .map_err(|error| match error {
            HttpError::Status(404) => refused(format!("Nothing answers on port {port} there.")),
            error => refused(format!("Port {port} could not be opened here: {error}.")),
        })?;
    let listening = listen_near(port).await;
    let (local_port, v4, v6) = listening
        .map_err(|error| refused(format!("Port {port} could not be opened here: {error}.")))?;
    // Asked twice at once, the first one stays.
    if let Some(open) = known(&core, &key, port) {
        return Ok(open);
    }
    let listening = Task::spawn(serve(core.clone(), key.clone(), port, v4, v6));
    core.with(|state| {
        let (server, changes) = state.server(&key)?;
        server.forwards.push(Forward {
            port,
            local_port,
            _listening: listening,
        });
        changes.ports = true;
        Some(())
    })
    .ok_or(CommandError::Stopped)?;
    Ok(ForwardedPort {
        server: key,
        port,
        local_port,
    })
}

pub(crate) fn close(core: &Core, key: &ServerKey, port: u16) {
    core.with(|state| {
        if let Some((server, changes)) = state.server(key) {
            server.forwards.retain(|held| held.port != port);
            changes.ports = true;
        }
    });
}

pub(crate) fn list(key: &ServerKey, forwards: &[Forward]) -> Vec<ForwardedPort> {
    let forwarded = |held: &Forward| ForwardedPort {
        server: key.clone(),
        port: held.port,
        local_port: held.local_port,
    };
    forwards.iter().map(forwarded).collect()
}
