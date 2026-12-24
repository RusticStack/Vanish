//! A dev server of this computer for the app on another one: the bytes of one connection, passed on
//! as they are. Only to a port the list of dev servers has, so that nothing else that listens on
//! this computer alone can be reached through here.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use http::{HeaderValue, Method, Request, Response, StatusCode, header};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;
use vanish_http::{Body, empty};

use crate::server::Server;

pub(crate) const PATH: &str = "/api/ports/";
/// What the connection turns into.
const PROTOCOL: &str = "vanish-port";
/// A page opens many connections at once; the list is not made again for each.
const KNOWN_FOR: Duration = Duration::from_secs(30);
const CONNECT_WITHIN: Duration = Duration::from_secs(5);

/// The ports the list had, and when.
#[derive(Default)]
pub(crate) struct Ports(Mutex<HashMap<u16, Instant>>);

impl Ports {
    fn is_known(&self, port: u16) -> bool {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.retain(|_, seen| seen.elapsed() < KNOWN_FOR);
        known.contains_key(&port)
    }

    async fn has(&self, server: &Server, port: u16) -> bool {
        if self.is_known(port) {
            return true;
        }
        let servers = server.machine.local_servers.read(&[]).await;
        let found = servers.iter().any(|found| found.port == u64::from(port));
        if found {
            let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            known.insert(port, Instant::now());
        }
        found
    }
}

/// Dev servers listen on either address of `localhost`.
async fn connect(port: u16) -> Option<TcpStream> {
    let addresses = [
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
    ];
    let connecting = TcpStream::connect(addresses.as_slice());
    tokio::time::timeout(CONNECT_WITHIN, connecting)
        .await
        .ok()?
        .ok()
}

/// Answers a path below [`PATH`].
pub(crate) async fn answer(server: Arc<Server>, mut request: Request<Incoming>) -> Response<Body> {
    let port = request
        .uri()
        .path()
        .strip_prefix(PATH)
        .and_then(|port| port.parse::<u16>().ok());
    let Some(port) = port.filter(|port| *port > 0) else {
        return empty(StatusCode::NOT_FOUND);
    };
    let wanted = request
        .headers()
        .get(header::UPGRADE)
        .is_some_and(|value| value == PROTOCOL);
    if request.method() != Method::GET || !wanted {
        return empty(StatusCode::BAD_REQUEST);
    }
    if !server.ports.has(&server, port).await {
        return empty(StatusCode::NOT_FOUND);
    }
    let Some(mut there) = connect(port).await else {
        return empty(StatusCode::NOT_FOUND);
    };
    let here = hyper::upgrade::on(&mut request);
    server.spawn(async move {
        if let Ok(here) = here.await {
            let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(here), &mut there).await;
        }
    });
    let mut response = empty(StatusCode::SWITCHING_PROTOCOLS);
    let headers = response.headers_mut();
    headers.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    headers.insert(header::UPGRADE, HeaderValue::from_static(PROTOCOL));
    response
}
