//! Many connections over one pair of pipes: the way to a server's socket inside a WSL distribution,
//! where nothing forwards a port and each start of `wsl.exe` takes a noticeable time.
//!
//! A frame is the number of its connection, its kind and a length (4, 1 and 4 bytes, big endian),
//! then for [`DATA`] so many bytes. No side sends more than the other has room for, so a connection
//! nobody reads holds up only itself.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::AbortHandle;

/// Printed before the first frame: whatever comes before it is not ours.
pub(crate) const READY_LINE: &str = "@vanish-tunnel";
/// Bytes a side may send before the other has passed them on.
const WINDOW: usize = 256 * 1024;
const CHUNK: u32 = 32 * 1024;

const OPEN: u8 = 0;
const DATA: u8 = 1;
/// This side sends no more.
const END: u8 = 2;
/// The length says how many bytes were passed on.
const CREDIT: u8 = 3;
/// The connection is gone.
const RESET: u8 = 4;

struct Frame {
    id: u32,
    kind: u8,
    length: u32,
    data: Vec<u8>,
}

impl Frame {
    fn plain(id: u32, kind: u8, length: u32) -> Self {
        Self {
            id,
            kind,
            length,
            data: Vec::new(),
        }
    }
}

struct Stream {
    /// None once the other side sends no more.
    incoming: Option<mpsc::UnboundedSender<Vec<u8>>>,
    credit: Arc<Semaphore>,
    task: AbortHandle,
}

#[derive(Default)]
struct Streams {
    open: HashMap<u32, Stream>,
    next: u32,
}

/// One end of the pipes.
#[derive(Clone)]
pub(crate) struct Relay {
    streams: Arc<Mutex<Streams>>,
    out: mpsc::Sender<Frame>,
}

impl Relay {
    /// The future carries the connections and ends with the pipes.
    pub(crate) fn new(
        from: impl AsyncRead + Unpin,
        to: impl AsyncWrite + Unpin,
    ) -> (Self, impl Future<Output = io::Result<()>>) {
        Self::accepting(
            from,
            to,
            None::<fn() -> std::future::Ready<io::Result<TcpStream>>>,
        )
    }

    fn accepting<S, F>(
        from: impl AsyncRead + Unpin,
        to: impl AsyncWrite + Unpin,
        connect: Option<impl Fn() -> F>,
    ) -> (Self, impl Future<Output = io::Result<()>>)
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
        F: Future<Output = io::Result<S>> + Send + 'static,
    {
        let (out, frames) = mpsc::channel(64);
        let relay = Self {
            streams: Arc::default(),
            out,
        };
        let receiving = relay.clone();
        let run = async move {
            let result = tokio::select! {
                result = receiving.receive(from, connect) => result,
                result = send(to, frames) => result,
            };
            for (_, stream) in receiving.streams().open.drain() {
                stream.task.abort();
            }
            result
        };
        (relay, run)
    }

    fn streams(&self) -> MutexGuard<'_, Streams> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Carries a connection to the other end until it closes.
    pub(crate) fn carry<S>(&self, connection: S)
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let id = {
            let mut streams = self.streams();
            loop {
                streams.next = streams.next.wrapping_add(1);
                if !streams.open.contains_key(&streams.next) {
                    break streams.next;
                }
            }
        };
        let out = self.out.clone();
        self.open(id, async move {
            // Refused only once the pipes are gone.
            let _ = out.send(Frame::plain(id, OPEN, 0)).await;
            Ok(connection)
        });
    }

    fn open<S>(&self, id: u32, connect: impl Future<Output = io::Result<S>> + Send + 'static)
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (incoming, received) = mpsc::unbounded_channel();
        let credit = Arc::new(Semaphore::new(WINDOW));
        let (relay, allowed) = (self.clone(), Arc::clone(&credit));
        // Held while the task starts, so that it cannot end before it is in the list.
        let mut streams = self.streams();
        let task = tokio::spawn(async move {
            let ended = match connect.await {
                Ok(connection) => pass(id, connection, received, &allowed, &relay.out).await,
                Err(error) => Err(error),
            };
            relay.streams().open.remove(&id);
            if ended.is_err() {
                let _ = relay.out.send(Frame::plain(id, RESET, 0)).await;
            }
        });
        streams.open.insert(
            id,
            Stream {
                incoming: Some(incoming),
                credit,
                task: task.abort_handle(),
            },
        );
    }

    async fn receive<S, F>(
        &self,
        from: impl AsyncRead + Unpin,
        connect: Option<impl Fn() -> F>,
    ) -> io::Result<()>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
        F: Future<Output = io::Result<S>> + Send + 'static,
    {
        let mut from = BufReader::new(from);
        loop {
            let id = match from.read_u32().await {
                Ok(id) => id,
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(error) => return Err(error),
            };
            let kind = from.read_u8().await?;
            let length = from.read_u32().await?;
            if kind == DATA {
                if length > CHUNK {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let mut data = vec![0; length as usize];
                from.read_exact(&mut data).await?;
                let streams = self.streams();
                if let Some(incoming) = streams.open.get(&id).and_then(|s| s.incoming.as_ref()) {
                    // A connection that has just closed takes nothing more.
                    let _ = incoming.send(data);
                }
                continue;
            }
            if kind == OPEN {
                if let Some(connect) = &connect {
                    self.open(id, connect());
                }
                continue;
            }
            let mut streams = self.streams();
            match kind {
                END => {
                    if let Some(stream) = streams.open.get_mut(&id) {
                        stream.incoming = None;
                    }
                }
                CREDIT => {
                    if let Some(stream) = streams.open.get(&id) {
                        let room = WINDOW - stream.credit.available_permits().min(WINDOW);
                        stream.credit.add_permits(room.min(length as usize));
                    }
                }
                RESET => {
                    if let Some(stream) = streams.open.remove(&id) {
                        stream.task.abort();
                    }
                }
                _ => return Err(io::ErrorKind::InvalidData.into()),
            }
        }
    }
}

/// Connects the pipes of this process with a server until they close. `server` is the path of its
/// socket, or its port on 127.0.0.1.
///
/// # Errors
/// When the pipes break, or carry something else.
#[cfg(unix)]
pub async fn serve(server: String) -> io::Result<()> {
    let (from, mut to) = (tokio::io::stdin(), tokio::io::stdout());
    to.write_all(format!("{READY_LINE}\n").as_bytes()).await?;
    to.flush().await?;
    if let Ok(port) = server.parse::<u16>() {
        let connect = move || TcpStream::connect(("127.0.0.1", port));
        Relay::accepting(from, to, Some(connect)).1.await
    } else {
        let connect = move || tokio::net::UnixStream::connect(server.clone());
        Relay::accepting(from, to, Some(connect)).1.await
    }
}

/// Relays every connection to `listener` until the pipes close.
pub(crate) async fn forward(
    listener: TcpListener,
    from: impl AsyncRead + Unpin,
    to: impl AsyncWrite + Unpin,
) {
    let (relay, run) = Relay::new(from, to);
    let accept = async {
        loop {
            match listener.accept().await {
                Ok((connection, _)) => {
                    // Many answers are small and somebody waits for them.
                    let _ = connection.set_nodelay(true);
                    relay.carry(connection);
                }
                // One connection failed, or too many are open.
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    };
    tokio::select! {
        () = accept => {}
        _ = run => {}
    }
}

async fn send(
    mut to: impl AsyncWrite + Unpin,
    mut frames: mpsc::Receiver<Frame>,
) -> io::Result<()> {
    let mut bytes = Vec::new();
    while let Some(frame) = frames.recv().await {
        let mut next = Some(frame);
        while let Some(frame) = next {
            bytes.extend_from_slice(&frame.id.to_be_bytes());
            bytes.push(frame.kind);
            bytes.extend_from_slice(&frame.length.to_be_bytes());
            bytes.extend_from_slice(&frame.data);
            next = (bytes.len() < WINDOW)
                .then(|| frames.try_recv().ok())
                .flatten();
        }
        to.write_all(&bytes).await?;
        to.flush().await?;
        bytes.clear();
    }
    Ok(())
}

/// Passes bytes both ways until both ends are done. An error ends both.
async fn pass(
    id: u32,
    connection: impl AsyncRead + AsyncWrite,
    mut received: mpsc::UnboundedReceiver<Vec<u8>>,
    credit: &Semaphore,
    out: &mpsc::Sender<Frame>,
) -> io::Result<()> {
    let gone = |_| io::Error::from(io::ErrorKind::BrokenPipe);
    let (mut read, mut write) = tokio::io::split(connection);
    let there = async {
        let mut buffer = vec![0; CHUNK as usize];
        loop {
            let data = match read.read(&mut buffer).await? {
                0 => return out.send(Frame::plain(id, END, 0)).await.map_err(gone),
                count => buffer[..count].to_vec(),
            };
            let length = u32::try_from(data.len()).unwrap_or(CHUNK);
            if let Ok(room) = credit.acquire_many(length).await {
                room.forget();
            }
            let frame = Frame {
                id,
                kind: DATA,
                length,
                data,
            };
            out.send(frame).await.map_err(gone)?;
        }
    };
    let back = async {
        while let Some(data) = received.recv().await {
            write.write_all(&data).await?;
            let length = u32::try_from(data.len()).unwrap_or(CHUNK);
            out.send(Frame::plain(id, CREDIT, length))
                .await
                .map_err(gone)?;
        }
        write.shutdown().await
    };
    tokio::try_join!(there, back).map(|_| ())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// Relays connections to `server`; the address to connect to.
    async fn relayed(server: std::net::SocketAddr) -> std::net::SocketAddr {
        let (near, far) = tokio::io::duplex(1024);
        let (near_in, near_out) = tokio::io::split(near);
        let (far_in, far_out) = tokio::io::split(far);
        let (_, serving) =
            Relay::accepting(far_in, far_out, Some(move || TcpStream::connect(server)));
        tokio::spawn(serving);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(forward(listener, near_in, near_out));
        address
    }

    /// Answers with what it got, once that has ended.
    async fn echo() -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let (mut read, mut write) = stream.split();
                    let _ = tokio::io::copy(&mut read, &mut write).await;
                });
            }
        });
        address
    }

    #[tokio::test]
    async fn connections_do_not_wait_for_each_other() {
        let address = relayed(echo().await).await;
        // Nobody reads its answers, which are more than there is room for.
        let mut stuck = TcpStream::connect(address).await.unwrap();
        let flood = async {
            let block = vec![7; 1024 * 1024];
            for _ in 0..64 {
                if stuck.write_all(&block).await.is_err() {
                    break;
                }
            }
        };
        let others = async {
            for size in [1, 40_000, 3_000_000] {
                let sent: Vec<u8> = (0..size).map(|at: u32| (at % 251) as u8).collect();
                let stream = TcpStream::connect(address).await.unwrap();
                let (mut read, mut write) = stream.into_split();
                let written = sent.clone();
                tokio::spawn(async move {
                    write.write_all(&written).await.unwrap();
                    write.shutdown().await.unwrap();
                });
                let mut got = Vec::new();
                read.read_to_end(&mut got).await.unwrap();
                assert_eq!(got.len(), sent.len());
                assert!(got == sent);
            }
        };
        let done = tokio::time::timeout(Duration::from_secs(60), async {
            tokio::select! {
                () = async { flood.await; std::future::pending().await } => {}
                () = others => {}
            }
        });
        done.await.unwrap();
    }

    #[tokio::test]
    async fn a_server_that_is_gone_closes_the_connection() {
        let gone = {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            listener.local_addr().unwrap()
        };
        let address = relayed(gone).await;
        let mut stream = TcpStream::connect(address).await.unwrap();
        let read = tokio::time::timeout(Duration::from_secs(30), stream.read_u8());
        assert!(read.await.unwrap().is_err());
    }
}
