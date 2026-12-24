//! Where the server's own browser loads the files that the server shows. A server that clients
//! reach through a socket file has no address for it, so it gets one on 127.0.0.1 that answers only
//! reads of files. The key in a file's address is what lets a program in, as at the main door.

use std::convert::Infallible;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use http::{Method, Request, Response, StatusCode};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use vanish_http::{ASSETS, Body, empty};

use crate::server::Server;

const CONNECTIONS: usize = 64;
/// A connection that sends no whole head for so long is closed.
const HEAD_WITHIN: Duration = Duration::from_secs(30);

impl Server {
    /// The address of an asset for the server's own browser.
    pub(crate) async fn own_address(self: &Arc<Self>, asset: &str) -> std::io::Result<String> {
        let origin = self.files_origin.get_or_try_init(|| async {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
            let origin = format!("http://{}", listener.local_addr()?);
            let assets = self.assets.clone();
            self.spawn(serve(listener, move |request| {
                let assets = assets.clone();
                async move { assets.answer(request).await }
            }));
            Ok::<_, std::io::Error>(origin)
        });
        Ok(format!("{}{asset}", origin.await?))
    }
}

async fn serve<A, F>(listener: TcpListener, files: A)
where
    A: Fn(Request<Incoming>) -> F + Clone + Send + 'static,
    F: Future<Output = Response<Body>> + Send + 'static,
{
    let slots = Arc::new(Semaphore::new(CONNECTIONS));
    loop {
        // Never closed.
        let Ok(slot) = Arc::clone(&slots).acquire_owned().await else {
            return;
        };
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                // Too many open files, say: it goes on when some are closed.
                tracing::warn!(%error, "the browser could not reach the server's files");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let files = files.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let service = service_fn(move |request: Request<Incoming>| {
                let reads = matches!(*request.method(), Method::GET | Method::HEAD);
                let answer = (reads && request.uri().path().starts_with(ASSETS))
                    .then(|| files(request));
                async move {
                    Ok::<_, Infallible>(match answer {
                        Some(answer) => answer.await,
                        None => empty(StatusCode::NOT_FOUND),
                    })
                }
            });
            // A connection that breaks is the browser's business.
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEAD_WITHIN)
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpStream;

    use super::*;

    #[tokio::test]
    async fn only_files_can_be_read() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let serving = tokio::spawn(serve(listener, |_| async { empty(StatusCode::NO_CONTENT) }));
        for (line, status) in [
            ("GET /api/assets/key/page.html", "204"),
            ("HEAD /api/assets/key/page.html", "204"),
            ("POST /api/assets/key/page.html", "404"),
            ("GET /ws", "404"),
            ("POST /api/shutdown", "404"),
        ] {
            let mut stream = TcpStream::connect(address).await.unwrap();
            let head = format!("{line} HTTP/1.1\r\nhost: {address}\r\nconnection: close\r\n\r\n");
            stream.write_all(head.as_bytes()).await.unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).await.unwrap();
            assert_eq!(answer.split(' ').nth(1), Some(status), "{line}: {answer}");
        }
        serving.abort();
    }
}
