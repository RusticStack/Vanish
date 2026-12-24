//! What the server offers of the browser: to the app's requests, to its streams and to agents.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::runtime::Handle;
use tokio::sync::broadcast;
use vanish_contracts::{
    PreviewAdjustInput, PreviewClearProfileError, PreviewCloseInput, PreviewError, PreviewEvent,
    PreviewListResult, PreviewOpenInput, PreviewReportProfilesInput, PreviewResizeInput,
    PreviewSessionSnapshot, lit,
};
use vanish_preview_wire::address::{self, AddressError};
use vanish_preview_wire::stream::Open;
use vanish_rpc::ws::WebSocket;

use crate::agent::{Operation, Request};
use crate::browsers::{Browsers, BrowsersOptions, remove_folder};
use crate::error::OperationError;
use crate::manager::{Adjustment, Opening};
use crate::page::WORLD;
use crate::shot::{PagePicture, PageShot, PictureError};
use crate::tabs::Service;

/// Files a viewer may give a page's file picker at once, and their size together.
const UPLOADS: usize = 20;
const UPLOAD_BYTES: u64 = 100 * 1024 * 1024;

pub struct PreviewOptions {
    pub browsers: BrowsersOptions,
    /// Where recordings go, among the attachments of the chats.
    pub attachments: PathBuf,
    /// Where agents save screenshots.
    pub screenshots: PathBuf,
    /// How long a page nobody looks at still draws; none means the usual time.
    pub unwatched: Option<Duration>,
    pub runtime: Handle,
}

/// The browser that agents and the user share. Nothing runs until a tab is opened.
#[derive(Clone)]
pub struct Preview(pub(crate) Arc<Service>);

impl Preview {
    #[must_use]
    pub fn new(mut options: PreviewOptions) -> Self {
        options
            .browsers
            .scripts
            .push((WORLD, include_str!("viewer/clipboard.js")));
        let folder = options.browsers.folder.clone();
        Self(Service::new(
            Browsers::new(options.browsers),
            &folder,
            options.attachments,
            options.screenshots,
            options.unwatched,
            options.runtime,
        ))
    }

    /// Removes what an earlier run left: downloads and the folders of ended browsers.
    pub async fn clean(&self) -> std::io::Result<()> {
        self.0.clean().await
    }

    /// Ends every tab and browser.
    pub async fn close(&self) {
        self.0.close().await;
    }

    /// The processes of the browsers that run now.
    #[must_use]
    pub fn processes(&self) -> Vec<u32> {
        let mut processes = self.0.browsers.processes();
        processes.extend(self.0.shots.pid());
        processes
    }

    // The app's requests ----------------------------------------------------------------------

    /// The changes of all tabs from now on.
    #[must_use]
    pub fn events(&self) -> broadcast::Receiver<PreviewEvent> {
        self.0.manager.events()
    }

    #[must_use]
    pub fn list(&self, thread: &str) -> PreviewListResult {
        self.0.manager.list(thread)
    }

    /// Opens a tab of the user. Its page starts in the background; whoever looks at the tab hears
    /// of a browser that cannot start.
    pub fn open(&self, input: PreviewOpenInput) -> Result<PreviewSessionSnapshot, PreviewError> {
        let url = input
            .url
            .as_deref()
            .map(address::normalize)
            .transpose()
            .map_err(invalid)?;
        let opening = Opening {
            thread_id: input.thread_id.to_string(),
            url,
            viewport: input.viewport,
            profile_id: input.profile_id,
            color_scheme: input.color_scheme,
            zoom_factor: input.zoom_factor,
            reveal: input.reveal,
            ..Opening::default()
        };
        let snapshot = self.0.manager.open(opening, |_| {});
        let service = Arc::clone(&self.0);
        let opened = snapshot.clone();
        self.0.runtime.spawn(async move {
            // The start itself is logged and told to viewers.
            let _ = service.ensure(&opened, None).await;
        });
        Ok(snapshot)
    }

    pub fn resize(
        &self,
        input: PreviewResizeInput,
    ) -> Result<PreviewSessionSnapshot, PreviewError> {
        let thread = input.thread_id.to_string();
        let snapshot = self
            .0
            .manager
            .resize(&thread, &input.tab_id, input.viewport.clone())
            .map_err(PreviewError::PreviewSessionLookupError)?;
        if let Some(tab) = self.0.tab(&thread, &input.tab_id) {
            self.0.runtime.spawn(async move {
                let Ok(_turn) = tab.control.system().await else {
                    return;
                };
                if let Err(error) = tab.apply_setting(input.viewport).await {
                    tracing::warn!(%error, "the size of a preview tab did not change");
                }
            });
        }
        Ok(snapshot)
    }

    pub fn adjust(
        &self,
        input: &PreviewAdjustInput,
    ) -> Result<PreviewSessionSnapshot, PreviewError> {
        let thread = input.thread_id.to_string();
        let adjustment = Adjustment {
            color_scheme: input.color_scheme,
            zoom_factor: input.zoom_factor,
            hard_reload: input.hard_reload == Some(true),
            clear: input.clear,
        };
        let snapshot = self
            .0
            .manager
            .adjust(&thread, &input.tab_id, adjustment)
            .map_err(PreviewError::PreviewSessionLookupError)?;
        if let Some(tab) = self.0.tab(&thread, &input.tab_id) {
            let applied = snapshot.clone();
            self.0.runtime.spawn(async move {
                let Ok(_turn) = tab.control.system().await else {
                    return;
                };
                if let Err(error) = tab.adjust(&applied, adjustment).await {
                    tracing::warn!(%error, "a setting of a preview tab did not change");
                }
            });
        }
        Ok(snapshot)
    }

    /// Closes one tab, or all of a chat.
    pub fn close_tabs(&self, input: &PreviewCloseInput) {
        let thread = input.thread_id.to_string();
        match &input.tab_id {
            Some(tab) => {
                self.0.close_tab(&thread, tab);
            }
            None => self.close_thread(&thread),
        }
    }

    /// Closes the tabs of a chat, such as one that is deleted.
    pub fn close_thread(&self, thread: &str) {
        for session in self.0.manager.list(thread).sessions {
            self.0.close_tab(thread, &session.tab_id);
        }
    }

    /// Forgets the cookies and all other data of a browser profile. Its open tabs start again.
    pub async fn clear_profile(&self, profile: &str) -> Result<(), PreviewClearProfileError> {
        self.0
            .browsers
            .clear_profile(profile)
            .await
            .map_err(|error| PreviewClearProfileError {
                tag: lit::PreviewClearProfileError,
                profile_id: profile.to_owned(),
                cause: serde_json::json!({ "message": error.to_string() }),
            })
    }

    /// Someone who tells which browser profiles the app has. They count until it is dropped.
    #[must_use]
    pub fn profiles(&self) -> ProfileReporter {
        ProfileReporter {
            number: self.0.profiles.client(),
            service: Arc::clone(&self.0),
        }
    }

    /// Draws a page that an agent wrote. Two are drawn at once.
    pub async fn picture(&self, shot: &PageShot) -> Result<PagePicture, PictureError> {
        self.0.shots.picture(&self.0.browsers, shot).await
    }

    // Agents ----------------------------------------------------------------------------------

    /// Runs one operation of an agent.
    pub async fn run(
        &self,
        request: Request,
        operation: Operation,
    ) -> Result<serde_json::Value, OperationError> {
        self.0.run(request, operation).await
    }

    // Viewers ---------------------------------------------------------------------------------

    /// Serves the pictures of a tab to one viewer, until it leaves or `stopped` ends.
    pub async fn watch<S: AsyncRead + AsyncWrite + Send>(
        &self,
        open: &Open,
        socket: WebSocket<S>,
        stopped: impl Future<Output = ()>,
    ) {
        crate::viewer::serve(&self.0, open, true, socket, stopped).await;
    }

    /// A file a page downloaded, with its name.
    #[must_use]
    pub fn download(&self, thread: &str, tab: &str, id: &str) -> Option<(PathBuf, String)> {
        let tab = self.0.tab(thread, tab)?;
        let state = tab.state();
        let saved = state.downloads.iter().find(|saved| saved.id == id)?;
        Some((saved.path.clone(), saved.name.clone()))
    }

    /// Begins to answer a page's file picker with files of the viewer's computer.
    #[must_use]
    pub fn upload(&self, thread: &str, tab: &str, chooser: &str) -> Option<Upload> {
        let tab = self.0.tab(thread, tab)?;
        let open = tab
            .state()
            .chooser
            .as_ref()
            .is_some_and(|open| open.id == chooser);
        open.then(|| Upload {
            folder: tab
                .upload_folder(&self.0)
                .join(uuid::Uuid::new_v4().to_string()),
            tab,
            chooser: chooser.to_owned(),
            files: Vec::new(),
            left: UPLOAD_BYTES,
            given: false,
        })
    }
}

fn invalid(error: AddressError) -> PreviewError {
    PreviewError::PreviewInvalidUrlError(error.into())
}

/// Reports the browser profiles of one connected app.
pub struct ProfileReporter {
    number: u64,
    service: Arc<Service>,
}

impl ProfileReporter {
    pub async fn report(&self, input: PreviewReportProfilesInput) {
        self.service.profiles.report(self.number, input).await;
    }
}

impl Drop for ProfileReporter {
    fn drop(&mut self) {
        self.service.profiles.leave(self.number);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UploadError {
    #[error("The files are too many or too large.")]
    TooLarge,
    #[error("The page's file picker is no longer open.")]
    Closed,
    #[error("The file could not be stored: {0}")]
    Storage(#[from] std::io::Error),
}

/// Files on their way to a page. The page may read them until its tab closes; those it does not get
/// go at once.
pub struct Upload {
    tab: Arc<crate::tabs::Tab>,
    chooser: String,
    folder: PathBuf,
    files: Vec<(PathBuf, tokio::fs::File)>,
    left: u64,
    given: bool,
}

impl Drop for Upload {
    fn drop(&mut self) {
        if self.given {
            return;
        }
        // Windows removes no file that is open.
        self.files.clear();
        let folder = std::mem::take(&mut self.folder);
        self.tab.runtime.spawn(async move {
            if let Err(error) = remove_folder(&folder).await {
                tracing::warn!(%error, "files for a preview page could not be removed");
            }
        });
    }
}

impl Upload {
    /// Begins a file. The page sees its name.
    pub async fn file(&mut self, name: &str) -> Result<(), UploadError> {
        if self.files.len() >= UPLOADS {
            return Err(UploadError::TooLarge);
        }
        // The folder of its tab goes now.
        if self.tab.state().closing {
            return Err(UploadError::Closed);
        }
        self.finish_file().await?;
        // A folder each: two files may have one name.
        let folder = self.folder.join(uuid::Uuid::new_v4().to_string());
        tokio::fs::create_dir_all(&folder).await?;
        let path = folder.join(safe_name(name));
        let file = tokio::fs::File::create_new(&path).await?;
        self.files.push((path, file));
        Ok(())
    }

    /// The next bytes of the file that was begun last.
    pub async fn write(&mut self, bytes: &[u8]) -> Result<(), UploadError> {
        self.left = self
            .left
            .checked_sub(bytes.len() as u64)
            .ok_or(UploadError::TooLarge)?;
        if let Some((_, file)) = self.files.last_mut() {
            file.write_all(bytes).await?;
        }
        Ok(())
    }

    async fn finish_file(&mut self) -> std::io::Result<()> {
        match self.files.last_mut() {
            Some((_, file)) => file.flush().await,
            None => Ok(()),
        }
    }

    /// Gives the files to the page; none means that the user chose nothing.
    pub async fn finish(mut self) -> Result<(), UploadError> {
        self.finish_file().await?;
        let paths: Vec<String> = self
            .files
            .iter()
            .map(|(path, _)| path.to_string_lossy().into_owned())
            .collect();
        self.files.clear();
        self.given = self.tab.answer_chooser(&self.chooser, &paths).await;
        if self.given {
            Ok(())
        } else {
            Err(UploadError::Closed)
        }
    }
}

/// The last part of a name, without what a file system gives a meaning.
fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let safe: String = last
        .chars()
        .map(|letter| match letter {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            letter if letter.is_control() => '_',
            letter => letter,
        })
        .collect();
    let safe = crate::text::prefix(safe.trim_end_matches(['.', ' ']), 120);
    let stem = safe.split('.').next().unwrap_or_default();
    let device = matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
    ) || (stem.len() == 4
        && matches!(
            stem.get(..3).map(str::to_ascii_uppercase).as_deref(),
            Some("COM" | "LPT")
        ));
    if safe.is_empty() || device {
        format!("file{safe}")
    } else {
        safe.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::safe_name;

    #[test]
    fn names_of_uploads_stay_in_their_folder() {
        for (name, safe) in [
            ("photo.png", "photo.png"),
            ("..\\..\\evil.exe", "evil.exe"),
            ("/etc/passwd", "passwd"),
            ("..", "file"),
            ("a:b?.txt", "a_b_.txt"),
            ("nul.txt", "filenul.txt"),
            ("com1", "filecom1"),
            ("x. . ", "x"),
        ] {
            assert_eq!(safe_name(name), safe, "{name}");
        }
    }
}
