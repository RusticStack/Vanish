//! What pages send and ask for: downloads and file pickers.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use vanish_contracts::{PreviewAutomationRecordingArtifact, PreviewNavStatusLoadFailedDownload};
use vanish_preview_wire::stream::FromServer;

use super::tab::Tab;
use crate::browser::Download;
use crate::control::ViewerId;
use crate::install::hex;
use crate::page::Chooser;
use crate::text;
use crate::time::iso_now;

/// How many finished downloads a tab keeps.
const KEPT: usize = 20;
/// Downloads of a tab at once.
const RUNNING: usize = 10;
const MAX_BYTES: u64 = 1024 * 1024 * 1024;

/// A finished download.
#[derive(Debug, Clone)]
pub(crate) struct Saved {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) bytes: u64,
    pub(crate) url: String,
    pub(crate) at: String,
}

/// The file picker a page waits for.
#[derive(Debug, Clone)]
pub(crate) struct OpenChooser {
    pub(crate) id: String,
    pub(crate) chooser: Chooser,
    pub(crate) accept: String,
    /// The viewer who was asked.
    offered: Option<ViewerId>,
}

/// A tab's folder. Its ids come from outside, so they only go in as a hash.
fn folder(root: &Path, tab: &Tab) -> PathBuf {
    let name = Sha256::digest(format!("{}\0{}", tab.thread, tab.id));
    root.join(hex(&name))
}

/// The end of a file name, when it is a harmless one: clients choose how to show a file by it.
fn extension(name: &str) -> Option<String> {
    let (stem, extension) = name.rsplit_once('.')?;
    let extension = extension.to_ascii_lowercase();
    let harmless = !stem.is_empty()
        && (1..=10).contains(&extension.len())
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric());
    harmless.then_some(extension)
}

#[cfg(unix)]
async fn only_owner(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).await
}

// Folders of the user's profile are the user's own already.
#[cfg(not(unix))]
#[allow(clippy::unused_async)]
async fn only_owner(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

async fn moved(from: &Path, to: &Path) -> io::Result<()> {
    if tokio::fs::rename(from, to).await.is_ok() {
        return Ok(());
    }
    // Another disk.
    tokio::fs::copy(from, to).await?;
    tokio::fs::remove_file(from).await
}

async fn remove(path: &Path) {
    if let Err(error) = tokio::fs::remove_file(path).await
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "a download of the preview browser could not be removed");
    }
}

impl Tab {
    /// Where the tab keeps the files a viewer gave its page. It goes with the downloads.
    pub(crate) fn upload_folder(&self, service: &super::Service) -> PathBuf {
        folder(&service.downloads, self).join("uploads")
    }

    /// Removes what the tab downloaded.
    pub(super) async fn remove_downloads(&self, root: &Path) {
        if let Err(error) = tokio::fs::remove_dir_all(folder(root, self)).await
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "the downloads of a preview tab could not be removed");
        }
    }

    pub(super) async fn save_download(self: Arc<Self>, download: Download) {
        let url = download.url.clone();
        let aborted = self.take_aborted(&url);
        let begins = {
            let mut state = self.state();
            let begins = state.downloading < RUNNING;
            state.downloading += usize::from(begins);
            begins
        };
        let saved = if begins {
            let saved = self.save(download).await;
            self.state().downloading -= 1;
            saved.unwrap_or_else(|error| {
                tracing::warn!(%error, "a download of the preview browser failed");
                None
            })
        } else {
            tracing::info!("a page began more downloads than a tab may have");
            download.cancel();
            None
        };
        // The end of the navigation can be told after the start of the download.
        let aborted = aborted.or_else(|| self.take_aborted(&url));
        let offered = saved
            .as_ref()
            .map(|saved| PreviewNavStatusLoadFailedDownload {
                id: saved.id.clone(),
                file_name: saved.name.clone(),
            });
        let shown = aborted == Some(self.state().generation) && self.page.url() == "about:blank";
        if let Some(saved) = saved
            && !shown
            && let Some(controller) = self.controller()
        {
            controller.push(FromServer::Download {
                id: saved.id,
                file_name: saved.name,
                size_bytes: saved.bytes,
            });
        }
        let closing = self.state().closing;
        if let Some(generation) = aborted
            && !closing
        {
            self.settle_aborted(generation, &url, offered);
        }
    }

    /// Nothing when it was given up or is too large.
    async fn save(&self, mut download: Download) -> io::Result<Option<Saved>> {
        let Some(service) = self.service.upgrade() else {
            return Ok(None);
        };
        let closed = self.page.closed();
        tokio::pin!(closed);
        let mut transfer = download.transfer();
        while transfer.ended.is_none() {
            let next = if transfer.received.max(transfer.total) > MAX_BYTES {
                None
            } else {
                tokio::select! {
                    // Nobody could open the file any more.
                    () = &mut closed => None,
                    next = download.changed() => match next {
                        Some(next) => Some(next),
                        None => return Ok(None),
                    },
                }
            };
            let Some(next) = next else {
                download.cancel();
                remove(&download.path).await;
                return Ok(None);
            };
            transfer = next;
        }
        if transfer.ended != Some(true) {
            return Ok(None);
        }
        let folder = self.own_folder(&service).await?;
        let id = uuid::Uuid::new_v4().to_string();
        let name = match extension(&download.suggested_name) {
            Some(extension) => format!("{id}.{extension}"),
            None => id.clone(),
        };
        let path = folder.join(name);
        moved(&download.path, &path).await?;
        only_owner(&path, 0o600).await?;
        let bytes = tokio::fs::metadata(&path).await?.len();
        if bytes > MAX_BYTES || self.state().closing {
            remove(&path).await;
            return Ok(None);
        }
        let name = match text::prefix(&download.suggested_name, 255) {
            "" => "download",
            name => name,
        };
        let saved = Saved {
            id,
            name: name.to_owned(),
            path,
            bytes,
            url: text::address(&download.url),
            at: iso_now(),
        };
        self.keep(saved.clone()).await;
        Ok(Some(saved))
    }

    /// The folder of the tab's downloads, made when it is needed.
    pub(crate) async fn own_folder(&self, service: &super::Service) -> io::Result<PathBuf> {
        let folder = folder(&service.downloads, self);
        tokio::fs::create_dir_all(&folder).await?;
        only_owner(&folder, 0o700).await?;
        Ok(folder)
    }

    async fn keep(&self, saved: Saved) {
        let evicted: Vec<Saved> = {
            let mut state = self.state();
            state.downloads.push(saved);
            let surplus = state.downloads.len().saturating_sub(KEPT);
            state.downloads.drain(..surplus).collect()
        };
        for old in evicted {
            remove(&old.path).await;
        }
    }

    /// Takes a viewer's video among the downloads and tells of it as of one of them.
    pub(crate) async fn keep_recording(
        &self,
        video: PreviewAutomationRecordingArtifact,
    ) -> FromServer {
        let path = PathBuf::from(video.path);
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        let name = format!("recording.{extension}");
        let bytes = u64::try_from(video.size_bytes).unwrap_or_default();
        self.keep(Saved {
            id: video.id.clone(),
            name: name.clone(),
            path,
            bytes,
            url: text::address(&self.page.url()),
            at: video.created_at,
        })
        .await;
        FromServer::Download {
            id: video.id,
            file_name: name,
            size_bytes: bytes,
        }
    }

    pub(super) fn chooser_opened(self: &Arc<Self>, chooser: Chooser) {
        let number = {
            let mut state = self.state();
            state.choosers += 1;
            state.choosers
        };
        let tab = Arc::clone(self);
        self.runtime.spawn(async move {
            let Some(accept) = tab.page.accepted_files(chooser).await else {
                return;
            };
            let previous = {
                let mut state = tab.state();
                if state.choosers != number || state.closing {
                    return;
                }
                state.chooser.replace(OpenChooser {
                    id: uuid::Uuid::new_v4().to_string(),
                    chooser,
                    accept: text::prefix(&accept, 1024).to_owned(),
                    offered: None,
                })
            };
            if let Some(previous) = previous {
                tab.tell(&FromServer::FileChooserClosed { id: previous.id });
            }
            tab.tell_chooser();
        });
    }

    /// Asks the viewer who controls the tab for files. Another viewer gets a new id, so that the
    /// answer of the one before does not count.
    pub(crate) fn tell_chooser(&self) {
        let Some(controller) = self.controller() else {
            return;
        };
        let (closed, message) = {
            let mut state = self.state();
            let Some(open) = &mut state.chooser else {
                return;
            };
            let mut closed = None;
            if open.offered != Some(controller.id) {
                let id = std::mem::replace(&mut open.id, uuid::Uuid::new_v4().to_string());
                closed = open.offered.replace(controller.id).map(|_| id);
            }
            let message = FromServer::FileChooser {
                id: open.id.clone(),
                multiple: open.chooser.multiple,
                accept: open.accept.clone(),
            };
            (closed, message)
        };
        if let Some(id) = closed {
            self.tell(&FromServer::FileChooserClosed { id });
        }
        controller.push(message);
    }

    pub(crate) fn close_chooser(&self, chooser: Chooser) {
        let closed = self.state().chooser.take_if(|open| open.chooser == chooser);
        if let Some(closed) = closed {
            self.tell(&FromServer::FileChooserClosed { id: closed.id });
        }
    }

    /// A file picker ends with its document.
    pub(super) fn check_chooser(self: &Arc<Self>) {
        let Some(chooser) = self.state().chooser.as_ref().map(|open| open.chooser) else {
            return;
        };
        let tab = Arc::clone(self);
        self.runtime.spawn(async move {
            if tab.page.accepted_files(chooser).await.is_none() {
                tab.close_chooser(chooser);
            }
        });
    }

    /// Answers the file picker for the viewer who was asked; false when it is not open any more.
    pub(crate) async fn answer_chooser(&self, id: &str, files: &[String]) -> bool {
        let controller = self.control.controller();
        let open = self.state().chooser.clone();
        let Some(open) = open
            .filter(|open| open.id == id && open.offered.is_some() && open.offered == controller)
        else {
            return false;
        };
        let files = if open.chooser.multiple {
            files
        } else {
            files.get(..1).unwrap_or(files)
        };
        if !files.is_empty() && self.page.choose_files(open.chooser, files).await.is_err() {
            return false;
        }
        self.close_chooser(open.chooser);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::extension;

    #[test]
    fn only_harmless_endings_reach_the_disk() {
        assert_eq!(extension("Report.PDF").as_deref(), Some("pdf"));
        assert_eq!(extension("archive.tar.gz").as_deref(), Some("gz"));
        for name in [
            "none",
            ".profile",
            "a.",
            "a.b/c",
            "a.exe\u{202e}",
            "a.toolongending",
        ] {
            assert_eq!(extension(name), None, "{name}");
        }
    }
}
