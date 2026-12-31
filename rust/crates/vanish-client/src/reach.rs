//! Getting to a server: which addresses may be opened, and what is in the way when one is not
//! reached.

use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::rc::Rc;
use std::time::Duration;

use serde::Deserialize;
use tokio::net::{TcpStream, lookup_host};

use crate::core::Core;
use crate::http::{self, HttpError};
use crate::{CommandError, ServerKey, ServerTarget};

/// How long the user waits for an answer they asked for.
const PATIENCE: Duration = Duration::from_secs(8);

/// The computer the Android emulator runs on, which is no computer of a tailnet.
const EMULATOR_HOST: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 2, 2));

/// Where the address of a server may lead.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Reach {
    #[default]
    Anywhere,
    /// Tailscale's addresses and nothing else: the connection itself is not encrypted, so on a
    /// phone nothing but the tailnet may carry it.
    Tailnet,
    /// Discovery must stop working when the VPN address disappears.
    FromTailnet(IpAddr),
}

impl Reach {
    fn allows(self, address: IpAddr) -> bool {
        match self {
            Self::Anywhere => true,
            Self::FromTailnet(local) => {
                vanish_tailnet::discovery::peer(local)
                    && local.is_ipv4() == address.is_ipv4()
                    && vanish_tailnet::discovery::peer(address)
            }
            Self::Tailnet => {
                is_tailnet(address)
                    || (cfg!(debug_assertions)
                        && (address.is_loopback() || address == EMULATOR_HOST))
            }
        }
    }
}

/// An address Tailscale gives out: 100.64.0.0/10 or fd7a:115c:a1e0::/48.
#[must_use]
pub const fn is_tailnet(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64,
        IpAddr::V6(v6) => matches!(v6.segments(), [0xfd7a, 0x115c, 0xa1e0, ..]),
    }
}

/// Why a server was not reached.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Trouble {
    #[error("No computer has this name.")]
    UnknownName,
    #[error("This is not a Tailscale address.")]
    NotTailnet,
    #[error("The computer is on, but Vanish does not run there.")]
    Refused,
    #[error("The computer does not answer. It may be asleep or off.")]
    Silent,
    #[error("Something other than Vanish answers there.")]
    NotVanish,
    /// The server answers only to the names Tailscale gives its computer.
    #[error("Vanish runs there under another name.")]
    OtherName,
    /// In the words of the server.
    #[error("{0}")]
    NotLetIn(String),
}

impl From<&io::Error> for Trouble {
    fn from(error: &io::Error) -> Self {
        if error.kind() == io::ErrorKind::ConnectionRefused {
            Self::Refused
        } else {
            Self::Silent
        }
    }
}

/// What a server says about itself to anybody who may connect.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    /// The name the computer has given itself.
    pub label: String,
    #[serde(default)]
    pub environment_id: Option<vanish_contracts::EnvironmentId>,
}

/// Opens `authority`, a `host:port`, if it may be opened.
pub(crate) async fn connect(authority: &str, reach: Reach) -> io::Result<TcpStream> {
    if reach == Reach::Anywhere {
        return TcpStream::connect(authority).await;
    }
    let found = lookup_host(authority)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::NotFound, Trouble::UnknownName))?;
    let mut problem = io::Error::new(io::ErrorKind::PermissionDenied, Trouble::NotTailnet);
    for address in found.filter(|address| reach.allows(address.ip())) {
        if let Reach::FromTailnet(local) = reach {
            let socket = if local.is_ipv4() {
                tokio::net::TcpSocket::new_v4()?
            } else {
                tokio::net::TcpSocket::new_v6()?
            };
            socket.bind((local, 0).into())?;
            return socket.connect(address).await;
        }
        match TcpStream::connect(address).await {
            Ok(stream) => return Ok(stream),
            Err(error) => problem = error,
        }
    }
    Err(problem)
}

/// What [`connect`] ran into.
pub(crate) fn trouble(error: &io::Error) -> Trouble {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<Trouble>())
        .cloned()
        .unwrap_or_else(|| error.into())
}

/// Asks an address once whether Vanish answers there. Nothing is kept.
pub(crate) async fn look(
    _: Rc<Core>,
    url: String,
    reach: Reach,
) -> Result<Result<Found, Trouble>, CommandError> {
    Ok(environment(url, reach).await)
}

pub(crate) async fn environment(url: String, reach: Reach) -> Result<Found, Trouble> {
    let mut target = ServerTarget::new(ServerKey::new(""), "", url);
    target.reach = reach;
    let asked = async {
        let body = http::get(&target, "/.well-known/vanish/environment", &[]).await?;
        let text = std::str::from_utf8(&body).map_err(|_| HttpError::Body)?;
        vanish_contracts::json::from_str(text).map_err(|_| HttpError::Body)
    };
    match tokio::time::timeout(PATIENCE, asked).await {
        Err(_) => Err(Trouble::Silent),
        Ok(Ok(found)) => Ok(found),
        Ok(Err(HttpError::Io(error))) => Err(trouble(&error)),
        Ok(Err(HttpError::Address)) => Err(Trouble::UnknownName),
        Ok(Err(HttpError::NotLetIn { code, .. })) if code == "host_refused" => {
            Err(Trouble::OtherName)
        }
        Ok(Err(HttpError::NotLetIn { message, .. })) => Err(Trouble::NotLetIn(message)),
        Ok(Err(_)) => Err(Trouble::NotVanish),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_tailscales_ranges_count() {
        for yes in ["100.64.0.1", "100.127.255.254", "fd7a:115c:a1e0::1"] {
            assert!(is_tailnet(yes.parse().unwrap()), "{yes}");
        }
        for no in [
            "100.63.0.1",
            "100.128.0.1",
            "192.168.1.2",
            "10.0.2.2",
            "fd00::1",
            "::1",
        ] {
            assert!(!is_tailnet(no.parse().unwrap()), "{no}");
        }
    }

    #[tokio::test]
    async fn an_address_outside_the_tailnet_is_not_opened() {
        let error = connect("192.0.2.1:9", Reach::Tailnet).await.unwrap_err();
        assert_eq!(trouble(&error), Trouble::NotTailnet);
        let error = connect("no-such-computer.invalid:9", Reach::Tailnet)
            .await
            .unwrap_err();
        assert_eq!(trouble(&error), Trouble::UnknownName);
    }
}
