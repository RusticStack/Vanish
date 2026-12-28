//! One read for the Git card and its dialog. Status subscriptions never start a mirror check.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use nsh_core::prelude::*;
use vanish_client::ServerKey;
use vanish_client::contracts::{GitHomeInput, GitHomes, GitMirrorComparison, Rpc, methods};
use vanish_client::git::homes;

use super::GitPlace;
use super::ask::ask;
use super::folders::{self, Folder};
use super::world::{self, At};
use crate::live::{self, Kept, Listeners};

pub(super) fn supported(server: &ServerKey) -> bool {
    live::client().map_or_else(crate::Live::fixtures, |client| {
        client.server(server).is_some_and(|server| {
            server
                .config
                .as_ref()
                .is_some_and(|config| config.environment.capabilities.git_homes)
        })
    })
}

/// One remote in the picker.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitRemoteOption {
    pub value: String,
    pub label: String,
}

/// A differing branch. Only a commit that may be lost can be kept.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitMirrorRow {
    pub name: String,
    pub label: String,
    pub commit: Option<String>,
}

/// What the selected mirror reported.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitMirrorReport {
    pub title: String,
    pub warning: bool,
    pub detail: Option<String>,
    pub last_error: Option<String>,
    pub branches: u32,
}

/// Local settings and the last comparison. The approval and branch tips stay in Rust.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct GitRemoteInfo {
    pub show: bool,
    pub options: Vec<GitRemoteOption>,
    pub primary: Option<String>,
    pub mirror: Option<String>,
    pub chosen_primary: Option<String>,
    pub chosen_mirror: Option<String>,
    pub warning: Option<String>,
    pub report: Option<GitMirrorReport>,
    pub ready_to_compare: bool,
    pub missing: Option<String>,
    pub blocked: Option<String>,
    pub large_files_error: Option<String>,
    pub download: Option<String>,
    pub upload: Option<String>,
    pub ask_download: bool,
}

/// The state of one visible checkout.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct GitRemoteState {
    pub folder: String,
    pub revision: u32,
    pub busy: bool,
    pub error: Option<String>,
    pub info: Option<GitRemoteInfo>,
}

thread_local! {
    static OPEN: RefCell<HashMap<Folder, Weak<Panel>>> = RefCell::new(HashMap::new());
}

pub(super) fn after_push(folder: &Folder) {
    if let Some(panel) = OPEN.with(|all| all.borrow().get(folder).and_then(Weak::upgrade))
        && !panel.listeners.is_empty()
    {
        panel.read(true);
    }
}

pub(super) fn sample_changed() {
    let open: Vec<_> = OPEN.with(|all| all.borrow().values().filter_map(Weak::upgrade).collect());
    for panel in open {
        panel.read(true);
    }
}

#[derive(Default)]
struct Data {
    info: Option<GitHomes>,
    comparison: Option<Result<GitMirrorComparison, String>>,
    error: Option<String>,
    reading: bool,
    writing: bool,
    pushed: bool,
    revision: u32,
}

struct Panel {
    folder: Folder,
    data: RefCell<Data>,
    listeners: Listeners<GitRemoteState>,
    read: RefCell<Option<Kept<()>>>,
    grace: RefCell<Option<Kept<()>>>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        for task in [&self.read, &self.grace] {
            if let Some(task) = task.take() {
                task.cancel();
            }
        }
    }
}

impl Panel {
    fn open(folder: Folder) -> Rc<Self> {
        if let Some(known) = OPEN.with(|all| all.borrow().get(&folder).and_then(Weak::upgrade)) {
            return known;
        }
        let panel = Rc::new(Self {
            folder: folder.clone(),
            data: RefCell::default(),
            listeners: Listeners::default(),
            read: RefCell::default(),
            grace: RefCell::default(),
        });
        OPEN.with(|all| {
            let mut all = all.borrow_mut();
            all.retain(|_, panel| panel.strong_count() > 0);
            all.insert(folder, Rc::downgrade(&panel));
        });
        panel.read(true);
        panel
    }

    fn available(&self) -> Result<(), String> {
        if !world::connected(&self.folder.server) {
            return Err("Not connected.".into());
        }
        if !supported(&self.folder.server) {
            return Err(
                "Update Vanish on the computer with this checkout to manage Git remotes.".into(),
            );
        }
        Ok(())
    }

    fn read(self: &Rc<Self>, compare: bool) {
        if let Some(task) = self.read.take() {
            task.cancel();
        }
        let mut data = self.data.borrow_mut();
        if data.writing {
            data.pushed |= compare;
            return;
        }
        data.revision = data.revision.wrapping_add(1);
        data.error = self.available().err();
        data.reading = data.error.is_none();
        let reading = data.reading;
        if !reading {
            data.info = None;
            data.comparison = None;
            if let Some(task) = self.grace.take() {
                task.cancel();
            }
        }
        drop(data);
        self.post();
        if !reading {
            return;
        }
        let weak = Rc::downgrade(self);
        let folder = self.folder.clone();
        self.read.replace(Some(folders::to_the_end(async move {
            let input = GitHomeInput { cwd: folder.path };
            let answer = ask::<methods::GitReadHomes>(&folder.server, input.clone()).await;
            let Some(panel) = weak.upgrade() else { return };
            if !panel.received(answer, compare) {
                return;
            }
            drop(panel);
            let result = ask::<methods::GitCompareMirror>(&folder.server, input).await;
            if let Some(panel) = weak.upgrade() {
                panel.compared(result);
            }
        })));
    }

    fn received(&self, answer: Result<GitHomes, String>, compare: bool) -> bool {
        let mut data = self.data.borrow_mut();
        let next = match answer {
            Ok(info) => Some(info),
            Err(error) => {
                data.error = Some(error);
                None
            }
        };
        let pair = next.as_ref().and_then(homes::pair);
        if compare || pair != data.info.as_ref().and_then(homes::pair) {
            data.comparison = None;
            if let Some(task) = self.grace.take() {
                task.cancel();
            }
        }
        let compare = compare && pair.is_some();
        data.info = next;
        data.reading = compare;
        drop(data);
        self.post();
        compare
    }

    fn compared(self: &Rc<Self>, answer: Result<GitMirrorComparison, String>) {
        let mut data = self.data.borrow_mut();
        let answer = answer.and_then(|comparison| {
            let pair = data.info.as_ref().and_then(homes::pair);
            if pair == Some((comparison.primary.as_str(), comparison.mirror.as_str())) {
                Ok(comparison)
            } else {
                Err("The selected remotes changed. Refresh to compare them again.".into())
            }
        });
        let delay = answer.as_ref().map_or(0, homes::grace);
        data.comparison = Some(answer);
        data.reading = false;
        drop(data);
        if delay > 0 {
            let weak = Rc::downgrade(self);
            self.grace.replace(Some(folders::to_the_end(async move {
                timer(Duration::from_millis(delay)).await;
                if let Some(panel) = weak.upgrade() {
                    panel.grace.take();
                    panel.post();
                }
            })));
        }
        self.post();
    }

    fn report(&self, result: &Result<GitMirrorComparison, String>) -> GitMirrorReport {
        match result {
            Ok(answer) => {
                let (title, warning) = homes::headline(answer.state, self.grace.borrow().is_some());
                GitMirrorReport {
                    title: title.into(),
                    warning: warning || answer.last_error.is_some(),
                    detail: homes::detail(answer),
                    last_error: answer.last_error.clone(),
                    branches: u32::try_from(answer.branches.len()).unwrap_or(u32::MAX),
                }
            }
            Err(why) => GitMirrorReport {
                title: "Could not compare".into(),
                warning: true,
                detail: Some(why.clone()),
                last_error: None,
                branches: 0,
            },
        }
    }

    fn now(&self) -> GitRemoteState {
        let data = self.data.borrow();
        let info = data.info.as_ref().map(|homes| {
            let summary = homes::summary(homes);
            let files = homes.large_files.as_ref();
            let download = files.and_then(|files| files.download.as_ref());
            let upload = files.and_then(|files| files.upload.as_ref());
            GitRemoteInfo {
                show: summary.show,
                options: homes
                    .remotes
                    .iter()
                    .map(|r| GitRemoteOption {
                        value: r.name.clone(),
                        label: homes::label(&r.name, r.host.as_deref()),
                    })
                    .collect(),
                primary: summary.primary,
                mirror: summary.mirror,
                chosen_primary: homes.chosen_primary.clone(),
                chosen_mirror: homes.mirror.clone(),
                warning: summary.warning,
                report: data.comparison.as_ref().map(|answer| self.report(answer)),
                ready_to_compare: homes::pair(homes).is_some()
                    && !data.reading
                    && data.comparison.is_none(),
                missing: summary.missing,
                blocked: summary.blocked.map(Into::into),
                large_files_error: homes.large_files_error.clone(),
                download: download.map(|e| e.address.clone()),
                upload: upload.map(|e| e.address.clone()),
                ask_download: download.is_some_and(|e| e.confirmation.is_some()),
            }
        });
        GitRemoteState {
            folder: self.folder.path.clone(),
            revision: data.revision,
            busy: data.reading || data.writing,
            error: data.error.clone(),
            info,
        }
    }

    fn post(&self) {
        if !self.listeners.is_empty() {
            self.listeners.post(&self.now());
        }
    }

    fn reviewed(&self, revision: u32) -> Result<std::cell::Ref<'_, Data>, String> {
        self.available()?;
        let data = self.data.borrow();
        if data.reading || data.writing || data.revision != revision || data.info.is_none() {
            return Err(
                "The repository changed. Review the refreshed details and try again.".into(),
            );
        }
        Ok(data)
    }

    async fn send<M: Rpc<Output = ()> + 'static>(
        self: Rc<Self>,
        input: M::Input,
    ) -> Result<(), String>
    where
        M::Input: 'static,
    {
        self.data.borrow_mut().writing = true;
        self.post();
        folders::to_the_end(async move {
            let result = ask::<M>(&self.folder.server, input).await;
            let pushed = {
                let mut data = self.data.borrow_mut();
                data.writing = false;
                std::mem::take(&mut data.pushed)
            };
            // The server already refreshes Git status. A failed transfer or config
            // change can have made partial progress, so reread these details too.
            if !self.listeners.is_empty() {
                self.read(pushed);
            }
            result
        })
        .await
    }
}

/// A Git panel shares its latest comparison with the open card for the same folder.
#[class]
pub struct GitRemotes {
    panel: Option<Rc<Panel>>,
    subscriptions: RefCell<Vec<u64>>,
}

impl Drop for GitRemotes {
    fn drop(&mut self) {
        if let Some(panel) = &self.panel {
            for id in self.subscriptions.take() {
                panel.listeners.remove(id);
            }
        }
    }
}

fn panel(this: Instance<GitRemotes>) -> Result<Rc<Panel>, String> {
    this.with(|remotes| remotes.panel.clone())
        .ok_or_else(|| "No checkout is selected.".into())
}

#[class]
impl GitRemotes {
    /// Share the first read with any open view of this checkout.
    pub fn new(place: GitPlace) -> GitRemotes {
        GitRemotes {
            panel: At::of(&place).folder.map(Panel::open),
            subscriptions: RefCell::default(),
        }
    }

    /// The last snapshot, without starting a request.
    pub fn now(&self) -> GitRemoteState {
        self.panel.as_ref().map_or_else(
            || GitRemoteState {
                error: Some("No checkout is selected.".into()),
                ..GitRemoteState::default()
            },
            |panel| panel.now(),
        )
    }

    /// Follow changes while the panel or dialog is visible.
    pub fn on_change(&self, #[args(state)] listener: Callback<GitRemoteState>) -> Stop {
        let Some(panel) = &self.panel else {
            return Stop::new(|| {});
        };
        let id = panel.listeners.add(listener);
        self.subscriptions.borrow_mut().push(id);
        let weak = Rc::downgrade(panel);
        Stop::new(move || {
            if let Some(panel) = weak.upgrade() {
                panel.listeners.remove(id);
            }
        })
    }

    /// Read the checkout again and compare the selected pair once.
    pub fn refresh(&self) {
        if let Some(panel) = &self.panel {
            panel.read(true);
        }
    }

    /// One visible branch of the latest comparison.
    pub fn branch(&self, index: u32) -> Option<GitMirrorRow> {
        let panel = self.panel.as_ref()?;
        let data = panel.data.borrow();
        let comparison = data.comparison.as_ref()?.as_ref().ok()?;
        let branch = comparison.branches.get(index as usize)?;
        Some(GitMirrorRow {
            name: branch.name.clone(),
            label: homes::branch_label(branch, panel.grace.borrow().is_some()).into(),
            commit: homes::rescuable(branch).map(|oid| oid.chars().take(12).collect()),
        })
    }

    /// Save the selected pair in this clone or clear it with two empty names.
    pub async fn save(
        this: Instance<Self>,
        revision: u32,
        primary: String,
        mirror: String,
    ) -> Result<(), String> {
        let panel = panel(this)?;
        let input = {
            let data = panel.reviewed(revision)?;
            let info = data.info.as_ref().ok_or("Refresh the Git remotes.")?;
            homes::choose(info, panel.folder.path.clone(), primary, mirror)?
        };
        panel.send::<methods::GitSetHomes>(input).await
    }

    /// Keep the reviewed mirror tip in a new branch without switching to it.
    pub async fn rescue(
        this: Instance<Self>,
        revision: u32,
        index: u32,
        local: String,
    ) -> Result<(), String> {
        let panel = panel(this)?;
        let input = {
            let data = panel.reviewed(revision)?;
            let comparison = data
                .comparison
                .as_ref()
                .and_then(|v| v.as_ref().ok())
                .ok_or("Refresh the mirror comparison.")?;
            homes::rescue(panel.folder.path.clone(), comparison, index as usize, local)?
        };
        panel.send::<methods::GitRescueMirror>(input).await
    }

    /// Fetch the missing large files for this revision and check them out.
    pub async fn download(
        this: Instance<Self>,
        revision: u32,
        approved: bool,
    ) -> Result<(), String> {
        let panel = panel(this)?;
        let input = {
            let data = panel.reviewed(revision)?;
            let info = data.info.as_ref().ok_or("Refresh the Git remotes.")?;
            homes::download(info, panel.folder.path.clone(), approved)?
        };
        panel.send::<methods::GitDownloadLargeFiles>(input).await
    }
}
