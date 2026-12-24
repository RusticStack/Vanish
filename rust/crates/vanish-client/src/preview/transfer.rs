//! Files between this computer and a page.

use std::io::Read;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use hyper::body::{Body, Frame, SizeHint};
use tokio::sync::mpsc;
use vanish_preview_wire::{stream, upload};

use crate::core::Core;
use crate::errors::CommandError;
use crate::{Client, Feed, Id, Pending, SaveStep, ServerKey, http, transfers};

const CHUNK: usize = 128 * 1024;
/// Sending files to a page is given up after this time.
const UPLOAD: Duration = Duration::from_secs(10 * 60);

impl Client {
    /// Saves a file the page downloaded, over whatever has that name.
    pub fn save_browser_download(
        &self,
        server: ServerKey,
        thread: &Id,
        tab: &str,
        id: &str,
        to: PathBuf,
    ) -> Feed<SaveStep> {
        let path = stream::download_path(thread, tab, id);
        self.transfer(move |core, id, out| transfers::save_path(core, server, id, path, to, out))
    }

    /// Answers the page's file chooser; no files cancel it. On an error it stays open.
    pub fn answer_file_chooser(
        &self,
        server: ServerKey,
        thread: &Id,
        tab: &str,
        chooser: &str,
        files: Vec<PathBuf>,
    ) -> Pending<()> {
        let path = stream::upload_path(thread, tab, chooser);
        self.answer(move |core| send(core, server, path, files))
    }
}

fn told(message: impl Into<String>) -> CommandError {
    CommandError::Refused {
        tag: None,
        message: message.into(),
    }
}

async fn send(
    core: Rc<Core>,
    server: ServerKey,
    path: String,
    files: Vec<PathBuf>,
) -> Result<(), CommandError> {
    let target = transfers::target(&core, &server)?;
    let sizes = tokio::task::spawn_blocking(move || {
        files
            .into_iter()
            .map(|path| {
                let about = std::fs::metadata(&path)?;
                if !about.is_file() {
                    return Err(std::io::Error::other("it is not a file"));
                }
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                Ok((upload::head(&name, about.len()), about.len(), path))
            })
            .collect::<std::io::Result<Vec<_>>>()
    });
    let files = sizes
        .await
        .map_err(|error| told(error.to_string()))?
        .map_err(|error| told(format!("The file cannot be read: {error}")))?;
    let body = Files::open(files);
    let answer = tokio::time::timeout(UPLOAD, http::post(&target, &path, body))
        .await
        .map_err(|_| told("Sending the files took too long."))?;
    transfers::check(answer).await.map(|_| ())
}

/// The files one after another, read by another thread as fast as they are sent.
struct Files {
    chunks: mpsc::Receiver<std::io::Result<Bytes>>,
    left: u64,
}

impl Files {
    fn open(files: Vec<(String, u64, PathBuf)>) -> Self {
        let left = files
            .iter()
            .map(|(head, size, _)| head.len() as u64 + size)
            .sum();
        let (out, chunks) = mpsc::channel(2);
        tokio::task::spawn_blocking(move || {
            let send = |chunk: Vec<u8>| out.blocking_send(Ok(chunk.into())).is_ok();
            let read = || -> std::io::Result<()> {
                for (head, size, path) in files {
                    // The size was announced; a file that grew is cut there.
                    let mut file = std::fs::File::open(path)?.take(size);
                    let mut left = size;
                    if !send(head.into_bytes()) {
                        return Ok(());
                    }
                    while left > 0 {
                        let mut chunk = vec![0; CHUNK];
                        let length = file.read(&mut chunk)?;
                        if length == 0 {
                            return Err(std::io::Error::other("a file changed while it was read"));
                        }
                        chunk.truncate(length);
                        left -= length as u64;
                        if !send(chunk) {
                            return Ok(());
                        }
                    }
                }
                Ok(())
            };
            if let Err(error) = read() {
                let _ = out.blocking_send(Err(error));
            }
        });
        Self { chunks, left }
    }
}

impl Body for Files {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<std::io::Result<Frame<Bytes>>>> {
        if self.left == 0 {
            return Poll::Ready(None);
        }
        self.chunks.poll_recv(context).map(|chunk| {
            let chunk = chunk?;
            if let Ok(bytes) = &chunk {
                self.left = self.left.saturating_sub(bytes.len() as u64);
            }
            Some(chunk.map(Frame::data))
        })
    }

    fn is_end_stream(&self) -> bool {
        self.left == 0
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}
