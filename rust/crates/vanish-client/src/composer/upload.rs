//! Attachments on their way to the server, a few at a time and with their progress.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use bytes::Bytes;
use hyper::body::{Body, Frame, SizeHint};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::json;
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
use vanish_contracts::{ChatAttachment, methods};

use super::files::{FileKind, Prepared};
use super::wire::{Reply, call, run};
use crate::connection::APP_HEADER;
use crate::core::Core;
use crate::{Client, CommandError, ServerKey, ServerTarget};

const AT_ONCE: usize = 3;
const CHUNK: usize = 128 * 1024;
/// An upload that moves nothing for this long is given up.
const STALLED: Duration = Duration::from_secs(5 * 60);

thread_local! {
    /// On the client's thread: the free places of each server.
    static PLACES: RefCell<HashMap<ServerKey, Rc<Semaphore>>> = RefCell::default();
}

/// An upload in progress.
pub struct Upload {
    /// Percent, in steps of 5.
    pub progress: watch::Receiver<u8>,
    /// Dropping it stops the upload and removes what the server has of it.
    pub reply: Reply<ChatAttachment>,
}

fn told(message: impl Into<String>) -> CommandError {
    CommandError::Refused {
        tag: None,
        message: message.into(),
    }
}

/// A file as the body of a request. It is read by another thread, as fast as it is sent.
struct FileBody {
    chunks: mpsc::Receiver<std::io::Result<Bytes>>,
    left: u64,
    sent: watch::Sender<u64>,
}

impl FileBody {
    fn open(path: std::path::PathBuf, size: u64) -> (Self, watch::Receiver<u64>) {
        let (out, chunks) = mpsc::channel(2);
        tokio::task::spawn_blocking(move || {
            let read = || -> std::io::Result<()> {
                let mut file = std::fs::File::open(path)?;
                loop {
                    let mut chunk = vec![0; CHUNK];
                    let length = file.read(&mut chunk)?;
                    chunk.truncate(length);
                    // The upload ended before the file did.
                    if length == 0 || out.blocking_send(Ok(chunk.into())).is_err() {
                        return Ok(());
                    }
                }
            };
            if let Err(error) = read() {
                let _ = out.blocking_send(Err(error));
            }
        });
        let (sent, seen) = watch::channel(0);
        let body = Self {
            chunks,
            left: size,
            sent,
        };
        (body, seen)
    }
}

impl Body for FileBody {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        if self.left == 0 {
            return Poll::Ready(None);
        }
        let changed = || std::io::Error::other("the file changed while it was read");
        match ready!(self.chunks.poll_recv(context)) {
            Some(Ok(chunk)) => {
                let length = chunk.len() as u64;
                let Some(left) = self.left.checked_sub(length) else {
                    return Poll::Ready(Some(Err(changed())));
                };
                self.left = left;
                self.sent.send_modify(|sent| *sent += length);
                Poll::Ready(Some(Ok(Frame::data(chunk))))
            }
            Some(Err(error)) => Poll::Ready(Some(Err(error))),
            None => Poll::Ready(Some(Err(changed()))),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.left == 0
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}

async fn post(
    server: &ServerTarget,
    path: &str,
    mime: &str,
    body: FileBody,
) -> Result<StatusCode, CommandError> {
    let failed = |_| told("Upload failed");
    let authority =
        crate::http::authority(&server.url).ok_or_else(|| told("Upload could not start"))?;
    let stream = crate::reach::connect(authority, server.reach)
        .await
        .map_err(|_| told("Upload could not start"))?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(failed)?;
    let driver = tokio::task::spawn_local(connection);
    // Also when the upload is stopped half way.
    let _driver = AbortOnDrop(driver.abort_handle());
    let request = Request::post(path)
        .header("host", authority)
        .header(APP_HEADER.0, APP_HEADER.1)
        .header("content-type", mime)
        .body(body)
        .map_err(|_| told("Upload could not start"))?;
    let response = sender.send_request(request).await.map_err(failed)?;
    Ok(response.status())
}

struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Tells the progress, and ends when nothing moves any more.
async fn watch_progress(mut sent: watch::Receiver<u64>, size: u64, progress: &watch::Sender<u8>) {
    // A closed channel means the body is through; then only the answer is waited for.
    while let Ok(Ok(())) = tokio::time::timeout(STALLED, sent.changed()).await {
        let done = *sent.borrow_and_update() * 20 / size.max(1);
        let percent = u8::try_from(done * 5).unwrap_or(100);
        progress.send_if_modified(|shown| std::mem::replace(shown, percent) != percent);
    }
    if sent.has_changed().is_err() {
        tokio::time::sleep(STALLED).await;
    }
}

async fn upload_now(
    core: &Core,
    server: &ServerKey,
    prepared: &Prepared,
    progress: &watch::Sender<u8>,
    stored: &RefCell<Option<String>>,
) -> Result<ChatAttachment, CommandError> {
    let about = json!({
        "type": kind_of(prepared),
        "name": prepared.name,
        "mimeType": prepared.mime,
        "sizeBytes": prepared.size,
    });
    let place = call::<methods::AttachmentsCreateUploadUrl>(core, server, &about, false).await?;
    stored.replace(Some(place.attachment_id.clone()));
    let target = core.with(|state| Some(state.servers.get(server)?.target.clone()));
    let target = target.ok_or(CommandError::Stopped)?;
    let (body, sent) = FileBody::open(prepared.path.clone(), prepared.size);
    let status = tokio::select! {
        status = post(&target, &place.relative_url, &prepared.mime, body) => status?,
        () = watch_progress(sent, prepared.size, progress) => return Err(told("Upload timed out")),
    };
    if !status.is_success() {
        return Err(told(format!("Upload rejected ({})", status.as_u16())));
    }
    attachment(prepared, &place.attachment_id)
}

/// What a message says about a file that is on the server as `id`.
fn attachment(prepared: &Prepared, id: &str) -> Result<ChatAttachment, CommandError> {
    let mut about = json!({
        "type": kind_of(prepared),
        "id": id,
        "name": prepared.name,
        "mimeType": prepared.mime,
        "sizeBytes": prepared.size,
    });
    if let Some(window) = &prepared.window {
        about["source"] = json!({
            "kind": "snap-shot",
            "capturedAt": window.taken_at,
            "appName": window.app,
            "windowTitle": window.title,
        });
    }
    serde_json::from_value(about)
        .map_err(|_| told(format!("'{}' cannot be attached.", prepared.name)))
}

fn kind_of(prepared: &Prepared) -> &'static str {
    match prepared.kind {
        FileKind::Image => "image",
        FileKind::File => "file",
    }
}

async fn remove(core: &Core, server: &ServerKey, attachment: &str) {
    let input = json!({ "attachmentId": attachment });
    // The server removes what no message uses by itself after a day.
    let _ = call::<methods::AttachmentsDelete>(core, server, &input, true).await;
}

/// Sends a file to the server.
pub fn upload(client: &Client, server: ServerKey, prepared: Prepared) -> Upload {
    let (progress, seen) = watch::channel(0);
    let (mut answer, reply) = oneshot::channel();
    drop(run(client, move |core| async move {
        let places = PLACES.with(|places| {
            let mut places = places.borrow_mut();
            let of_server = places.entry(server.clone());
            of_server
                .or_insert_with(|| Rc::new(Semaphore::new(AT_ONCE)))
                .clone()
        });
        let stored = RefCell::new(None);
        let work = async {
            let _place = places.acquire().await.map_err(|_| CommandError::Stopped)?;
            upload_now(&core, &server, &prepared, &progress, &stored).await
        };
        let result = tokio::select! {
            result = work => result,
            () = answer.closed() => Err(CommandError::Stopped),
        };
        if result.is_err()
            && let Some(attachment) = stored.take()
        {
            remove(&core, &server, &attachment).await;
        }
        // Nobody hears it when the upload was stopped.
        let _ = answer.send(result);
        Ok(())
    }));
    Upload {
        progress: seen,
        reply: Reply(reply),
    }
}

/// Removes an attachment that was uploaded and is not sent.
pub fn remove_upload(client: &Client, server: ServerKey, attachment: &ChatAttachment) {
    let id = match attachment {
        ChatAttachment::Image(image) => image.id.clone(),
        ChatAttachment::File(file) => file.id.clone(),
        ChatAttachment::Unknown(_) => return,
    };
    drop(run(client, move |core| async move {
        remove(&core, &server, &id).await;
        Ok(())
    }));
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    #[tokio::test]
    async fn a_body_is_the_file_and_a_file_that_shrank_is_no_upload() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("f");
        let content = vec![7u8; CHUNK * 2 + 5];
        std::fs::write(&path, &content).unwrap();
        let (body, sent) = FileBody::open(path.clone(), content.len() as u64);
        assert_eq!(body.size_hint().exact(), Some(content.len() as u64));
        assert_eq!(body.collect().await.unwrap().to_bytes(), content);
        assert_eq!(*sent.borrow(), content.len() as u64);

        let (body, _) = FileBody::open(path, content.len() as u64 + 1);
        assert!(body.collect().await.is_err());
    }

    #[test]
    fn a_captured_window_is_named_in_the_message() {
        let prepared = Prepared {
            id: "local".to_owned(),
            name: "window.png".to_owned(),
            kind: FileKind::Image,
            mime: "image/png".to_owned(),
            path: "window.png".into(),
            owned: true,
            size: 70,
            digest: None,
            window: Some(super::super::files::CapturedWindow {
                app: "Paint".to_owned(),
                title: "harbor.png".to_owned(),
                taken_at: "2026-12-24T13:00:00.000Z".to_owned(),
            }),
        };
        let ChatAttachment::Image(image) = attachment(&prepared, "file-1").unwrap() else {
            panic!("no picture");
        };
        let source = image.source.unwrap();
        assert_eq!(
            (source.app_name.as_str(), source.window_title.as_str()),
            ("Paint", "harbor.png")
        );
    }
}
