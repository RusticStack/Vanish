//! The listeners, what every request must pass, and the few paths the door answers itself.

use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
#[cfg(unix)]
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};

use crate::tailscale::{Tailnet, Tailscale};
use crate::watch::{Phase, Watched};
use crate::{
    APP_HEADER, ASSETS, App, Body, HOOKS, Limits, ORCHESTRATION_PROTOCOL, closing, empty,
    json_response, socket,
};

pub(crate) const BACKLOG: i32 = 511;
/// How long shutdown waits for connections to say goodbye.
const DRAIN: Duration = Duration::from_secs(5);
/// When Tailscale is asked again after an address change. It reports its own state a little
/// after its address appears.
const SETTLE: [Duration; 4] = [
    Duration::from_millis(300),
    Duration::from_secs(2),
    Duration::from_secs(8),
    Duration::from_secs(30),
];

#[derive(Debug, thiserror::Error)]
pub enum ListenError {
    #[error("Could not listen on 127.0.0.1:{port}: {source}")]
    Listen { port: u16, source: io::Error },
    #[cfg(unix)]
    #[error("Could not listen on {}: {source}", path.display())]
    Socket { path: PathBuf, source: io::Error },
    #[cfg(unix)]
    #[error("Another server is listening on {}.", path.display())]
    SocketInUse { path: PathBuf },
}

pub struct ServerOptions {
    /// 0 for any free port.
    pub port: u16,
    pub tailscale: Arc<dyn Tailscale>,
    pub limits: Limits,
}

pub(crate) struct State<A> {
    pub(crate) app: Arc<A>,
    limits: Limits,
    tailnet: Arc<Tailnet>,
    dropped: Dropped,
}

/// What a connection and its socket hold until both are gone.
#[derive(Clone)]
pub(crate) struct Held {
    _slot: Arc<OwnedSemaphorePermit>,
    _drain: mpsc::Sender<Infallible>,
}

/// Which listener took a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    ThisPc,
    Tailnet,
}

#[derive(Clone)]
pub(crate) struct Connection {
    side: Side,
    peer: IpAddr,
    /// Resolves when the listener or the server stops.
    pub(crate) stop: watch::Receiver<bool>,
    pub(crate) held: Held,
}

pub struct Server {
    port: u16,
    stop: watch::Sender<bool>,
    listening: watch::Receiver<Vec<SocketAddr>>,
    tailnet: Arc<Tailnet>,
    drained: mpsc::Receiver<Infallible>,
    #[cfg(unix)]
    socket: Option<crate::unix::SocketFile>,
}

/// A server on a Unix socket has no Tailscale listener, so it has nothing to ask.
#[cfg(unix)]
struct NoTailscale;

#[cfg(unix)]
impl Tailscale for NoTailscale {
    fn status(&self) -> crate::Run<'_> {
        Box::pin(async { Err(io::ErrorKind::NotFound.into()) })
    }

    fn whois(&self, _address: IpAddr) -> crate::Run<'_> {
        Box::pin(async { Err(io::ErrorKind::NotFound.into()) })
    }

    fn changes(&self) -> watch::Receiver<()> {
        watch::channel(()).1
    }
}

/// Where connections come from.
trait Listener: Send + 'static {
    type Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static;

    /// The next connection and the address of who made it.
    fn next(&self) -> impl Future<Output = io::Result<(Self::Stream, IpAddr)>> + Send;
}

impl Listener for TcpListener {
    type Stream = TcpStream;

    async fn next(&self) -> io::Result<(TcpStream, IpAddr)> {
        let (stream, peer) = self.accept().await?;
        // Small frames are the common case.
        let _ = stream.set_nodelay(true);
        Ok((stream, peer.ip().to_canonical()))
    }
}

#[cfg(unix)]
impl Listener for tokio::net::UnixListener {
    type Stream = tokio::net::UnixStream;

    async fn next(&self) -> io::Result<(Self::Stream, IpAddr)> {
        let (stream, _) = self.accept().await?;
        // Only this account can connect: it is this PC.
        Ok((stream, Ipv4Addr::LOCALHOST.into()))
    }
}

fn listen(address: SocketAddr) -> io::Result<TcpListener> {
    let socket = Socket::new(
        Domain::for_address(address),
        Type::STREAM,
        Some(Protocol::TCP),
    )?;
    // On Windows this would let another process take the port.
    #[cfg(unix)]
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&address.into())?;
    socket.listen(BACKLOG)?;
    TcpListener::from_std(socket.into())
}

impl Server {
    /// Listens on 127.0.0.1 at once, and on this PC's Tailscale address as soon as, and for as
    /// long as, Tailscale has one.
    pub fn bind<A: App>(app: Arc<A>, options: ServerOptions) -> Result<Self, ListenError> {
        let port = options.port;
        let failed = |source| ListenError::Listen { port, source };
        let loopback = listen((Ipv4Addr::LOCALHOST, port).into()).map_err(failed)?;
        let address = loopback.local_addr().map_err(failed)?;
        let (stop, stopped) = watch::channel(false);
        let (drain, drained) = mpsc::channel(1);
        let (listens, listening) = watch::channel(vec![address]);
        let tailnet = Arc::new(Tailnet::new(options.tailscale));
        let state = Arc::new(State {
            app,
            limits: options.limits,
            tailnet: Arc::clone(&tailnet),
            dropped: Dropped::default(),
        });
        tokio::spawn(accept(
            loopback,
            Side::ThisPc,
            Arc::clone(&state),
            stopped.clone(),
            drain.clone(),
        ));
        // Asked for here, so that no change can go unnoticed before the task runs.
        let changes = state.tailnet.tailscale.changes();
        tokio::spawn(follow(state, changes, address, stopped, drain, listens));
        Ok(Self {
            port: address.port(),
            stop,
            listening,
            tailnet,
            drained,
            #[cfg(unix)]
            socket: None,
        })
    }

    /// Listens on the Unix socket `path` only: no port on 127.0.0.1 or Tailscale, so that no other
    /// account of the machine can reach the server. This is how a server reached over SSH runs.
    /// Who connects counts as this PC, and every request passes the same checks.
    ///
    /// The socket is `0600`; put it in a folder that only this account can open. A socket file
    /// nobody listens on is replaced. The file is removed by [`Self::shutdown`] or on drop, and
    /// `<path>.lock` stays. [`Self::port`] is 0 and [`Self::listening`] is empty.
    ///
    /// # Errors
    /// If the path is too long or cannot be used, or a server is already listening on it.
    #[cfg(unix)]
    pub fn bind_socket<A: App>(
        app: Arc<A>,
        path: &Path,
        limits: Limits,
    ) -> Result<Self, ListenError> {
        let (listener, socket) = crate::unix::listen(path)?;
        let (stop, stopped) = watch::channel(false);
        let (drain, drained) = mpsc::channel(1);
        let tailnet = Arc::new(Tailnet::new(Arc::new(NoTailscale)));
        let state = Arc::new(State {
            app,
            limits,
            tailnet: Arc::clone(&tailnet),
            dropped: Dropped::default(),
        });
        tokio::spawn(accept(listener, Side::ThisPc, state, stopped, drain));
        Ok(Self {
            port: 0,
            stop,
            listening: watch::channel(Vec::new()).1,
            tailnet,
            drained,
            socket: Some(socket),
        })
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Where the server listens now, 127.0.0.1 first.
    #[must_use]
    pub fn listening(&self) -> watch::Receiver<Vec<SocketAddr>> {
        self.listening.clone()
    }

    /// Where the user's other devices find this one.
    #[must_use]
    pub fn on_tailnet(&self) -> OnTailnet {
        OnTailnet {
            listening: self.listening.clone(),
            tailnet: Arc::clone(&self.tailnet),
        }
    }

    /// Stops listening, closes sockets with "going away" and waits for them.
    pub async fn shutdown(mut self) {
        // Fails only when nothing is left to stop.
        let _ = self.stop.send(true);
        // At once, so that the next server can take the path while old connections say goodbye.
        #[cfg(unix)]
        drop(self.socket.take());
        let _ = tokio::time::timeout(DRAIN, self.drained.recv()).await;
    }
}

/// This server as the user's other devices see it.
#[derive(Clone)]
pub struct OnTailnet {
    listening: watch::Receiver<Vec<SocketAddr>>,
    tailnet: Arc<Tailnet>,
}

impl OnTailnet {
    /// None while Tailscale does not run.
    #[must_use]
    pub fn address(&self) -> Option<SocketAddr> {
        self.listening.borrow().get(1).copied()
    }

    /// The name of this PC in Tailscale's DNS.
    #[must_use]
    pub fn name(&self) -> Option<String> {
        let own = self.tailnet.own();
        (!own.dns_name.is_empty()).then(|| own.dns_name.clone())
    }

    /// Resolves when the address came, changed or went; `None` once the server stops.
    pub async fn changed(&mut self) -> Option<()> {
        self.listening.changed().await.ok()
    }
}

/// Resolves when told to stop, or when whoever would tell is gone.
pub(crate) async fn stopped(mut stop: watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

/// Keeps a listener on each of this PC's Tailscale addresses. Idle unless an address changes.
async fn follow<A: App>(
    state: Arc<State<A>>,
    mut changes: watch::Receiver<()>,
    this_pc: SocketAddr,
    stop: watch::Receiver<bool>,
    drain: mpsc::Sender<Infallible>,
    listens: watch::Sender<Vec<SocketAddr>>,
) {
    let mut watching = true;
    // Dropping a sender closes its listener and that listener's connections.
    let mut open: Vec<(IpAddr, watch::Sender<bool>)> = Vec::new();
    let mut asked = 0;
    let mut wait = Some(Duration::ZERO);
    loop {
        tokio::select! {
            () = stopped(stop.clone()) => return,
            changed = changes.changed(), if watching => {
                watching = changed.is_ok();
                asked = 0;
                wait = Some(SETTLE[0]);
            }
            () = tokio::time::sleep(wait.unwrap_or_default()), if wait.is_some() => {
                reconcile(&state, this_pc.port(), &drain, &mut open).await;
                let mut now = vec![this_pc];
                now.extend(open.iter().map(|(ip, _)| SocketAddr::new(*ip, this_pc.port())));
                listens.send_if_modified(|listening| {
                    let changed = *listening != now;
                    *listening = now;
                    changed
                });
                asked += 1;
                wait = SETTLE.get(asked).copied();
            }
        }
    }
}

async fn reconcile<A: App>(
    state: &Arc<State<A>>,
    port: u16,
    drain: &mpsc::Sender<Infallible>,
    open: &mut Vec<(IpAddr, watch::Sender<bool>)>,
) {
    let (own, phones) = state.tailnet.refresh().await;
    let wanted = &own.addresses;
    open.retain(|(address, _)| wanted.contains(address));
    for &address in wanted {
        if open.iter().any(|(open, _)| *open == address) {
            continue;
        }
        match listen(SocketAddr::new(address, port)) {
            Ok(listener) => {
                let (close, closed) = watch::channel(false);
                tokio::spawn(accept(
                    listener,
                    Side::Tailnet,
                    Arc::clone(state),
                    closed,
                    drain.clone(),
                ));
                open.push((address, close));
            }
            // A new address may not be ready yet; it is tried again while things settle.
            Err(error) => tracing::warn!(%address, %error, "could not listen on Tailscale"),
        }
    }
    vanish_tailnet::discovery::announce(open.iter().map(|(ip, _)| *ip), &phones, port);
}

/// Counts closed connections, to warn at once and then at most once a minute.
#[derive(Default)]
struct Dropped(Mutex<(u64, Option<Instant>)>);

impl Dropped {
    fn warn(&self) {
        let Ok(mut state) = self.0.lock() else {
            return;
        };
        state.0 += 1;
        if state
            .1
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(60))
        {
            tracing::warn!(
                closed_since_last_log = state.0,
                "closed a connection: too many are open"
            );
            *state = (0, Some(Instant::now()));
        }
    }
}

async fn accept<L: Listener, A: App>(
    listener: L,
    side: Side,
    state: Arc<State<A>>,
    stop: watch::Receiver<bool>,
    drain: mpsc::Sender<Infallible>,
) {
    let slots = Arc::new(Semaphore::new(state.limits.max_connections));
    let mut stopping = pin!(stopped(stop.clone()));
    loop {
        let accepted = tokio::select! {
            accepted = listener.next() => accepted,
            () = &mut stopping => return,
        };
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                tracing::warn!(%error, "could not accept a connection");
                // Out of file handles does not clear by itself at once.
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            state.dropped.warn();
            continue;
        };
        let connection = Connection {
            side,
            peer,
            stop: stop.clone(),
            held: Held {
                _slot: Arc::new(slot),
                _drain: drain.clone(),
            },
        };
        tokio::spawn(serve(stream, connection, Arc::clone(&state)));
    }
}

async fn serve<S, A: App>(stream: S, from: Connection, state: Arc<State<A>>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let limits = state.limits;
    let phase = Arc::new(Phase::default());
    let io = Watched::new(stream, Arc::clone(&phase), limits.header_timeout);
    let stop = from.stop.clone();
    let service = service_fn(move |request| {
        phase.request_read();
        let phase = Arc::clone(&phase);
        let response = handle(Arc::clone(&state), from.clone(), request);
        async move {
            let response = response.await;
            // An upgraded connection never waits for another head.
            if response.status() != StatusCode::SWITCHING_PROTOCOLS {
                phase.request_answered();
            }
            Ok::<_, Infallible>(response)
        }
    });
    let mut connection = pin!(
        http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(limits.idle_timeout)
            .max_buf_size(limits.max_head_bytes.max(8192))
            .serve_connection(TokioIo::new(io), service)
            .with_upgrades()
    );
    // A broken or slow connection is the client's business, not an error of the server.
    tokio::select! {
        _ = connection.as_mut() => {}
        () = stopped(stop) => {
            connection.as_mut().graceful_shutdown();
            let _ = tokio::time::timeout(DRAIN, connection).await;
        }
    }
}

fn refused(code: &str, message: &str) -> Response<Body> {
    closing(json_response(
        StatusCode::FORBIDDEN,
        &json!({ "code": code, "message": message }),
    ))
}

/// Keeps web pages from sending commands: one that reaches this server through its own name
/// fails on `Host`, one from elsewhere on `Origin`, and none can add the app header.
fn check<S: AsRef<str>>(
    headers: &HeaderMap,
    host: &str,
    names: &[S],
    addressed: bool,
) -> Result<(), Response<Body>> {
    let named = host.parse::<http::uri::Authority>().is_ok_and(|authority| {
        let authority_host = authority.host().trim_end_matches('.');
        !host.contains('@')
            && names
                .iter()
                .any(|name| name.as_ref().eq_ignore_ascii_case(authority_host))
    });
    if !named {
        return Err(refused(
            "host_refused",
            "The Host header of this request does not name this server.",
        ));
    }
    let host_bytes = host.as_bytes();
    let mut origins = headers.get_all(header::ORIGIN).iter();
    if origins.any(|origin| {
        let bytes = origin.as_bytes();
        bytes.len() != 7 + host_bytes.len()
            || !bytes[..7].eq_ignore_ascii_case(b"http://")
            || !bytes[7..].eq_ignore_ascii_case(host_bytes)
    }) {
        return Err(refused(
            "origin_refused",
            "Web pages cannot use this server.",
        ));
    }
    if !addressed && !headers.contains_key(APP_HEADER) {
        return Err(refused(
            "app_header_missing",
            "This request does not come from the Vanish app: it has no x-vanish-app header.",
        ));
    }
    Ok(())
}

/// Whether this reads a file by its signed address. Image and video views cannot add a header,
/// and the signature in the path says that the app was given this file.
fn by_signed_address(request: &Request<Incoming>) -> bool {
    let path = request.uri().path();
    matches!(*request.method(), Method::GET | Method::HEAD)
        && path.strip_prefix(ASSETS).is_some_and(|rest| {
            !rest.starts_with('/')
                && !rest.is_empty()
                && !rest.split('/').any(|part| part == "." || part == "..")
        })
}

/// Whether this calls a webhook by its secret address. Whoever calls one, a build server or a
/// script, knows nothing of the app header, and the app behind the door checks the secret.
fn by_secret_address(request: &Request<Incoming>) -> bool {
    *request.method() == Method::POST
        && request
            .uri()
            .path()
            .strip_prefix(HOOKS)
            .is_some_and(|rest| {
                rest.split_once('/').is_some_and(|(id, secret)| {
                    let part = |part: &str| !part.is_empty() && part != "." && part != "..";
                    part(id) && part(secret) && !secret.contains('/')
                })
            })
}

async fn handle<A: App>(
    state: Arc<State<A>>,
    from: Connection,
    mut request: Request<Incoming>,
) -> Response<Body> {
    // HTTP/1.1 requires exactly one Host.
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let (Some(Ok(host)), None) = (hosts.next().map(|host| host.to_str()), hosts.next()) else {
        return closing(empty(StatusCode::BAD_REQUEST));
    };
    let own = state.tailnet.own();
    // Programs on this PC are let in, whichever of its own addresses they use.
    let local = from.side == Side::ThisPc
        || from.peer == Ipv4Addr::LOCALHOST
        || own.addresses.contains(&from.peer);
    if !local && let Err(refusal) = state.tailnet.admit(from.peer).await {
        return refused("device_refused", &refusal.to_string());
    }
    const THIS_PC: &[&str] = &["127.0.0.1", "localhost"];
    let addressed = by_signed_address(&request) || by_secret_address(&request);
    let checked = match from.side {
        Side::ThisPc => check(request.headers(), host, THIS_PC, addressed),
        Side::Tailnet => check(request.headers(), host, &own.names, addressed),
    };
    if let Err(response) = checked {
        return response;
    }
    match (request.method(), request.uri().path()) {
        (&Method::GET, "/ws") => socket::upgrade(&*state.app, local, from, &mut request),
        (&Method::GET, "/.well-known/vanish/environment") => descriptor(state.app.environment()),
        _ => {
            if local {
                request.extensions_mut().insert(crate::FromThisPc);
            }
            request
                .extensions_mut()
                .insert(crate::PeerAddress(from.peer));
            state.app.route(request).await
        }
    }
}

fn descriptor(mut environment: Value) -> Response<Body> {
    environment["orchestrationProtocolVersion"] = ORCHESTRATION_PROTOCOL.into();
    environment["capabilities"]["wsAckWindow"] = 4.into();
    json_response(StatusCode::OK, &environment)
}
