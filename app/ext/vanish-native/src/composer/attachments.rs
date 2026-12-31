//! The files of a message: read, uploaded, shown with their progress, kept while the user looks
//! at other chats.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use nsh_core::prelude::timer;
use tokio::sync::{Mutex, watch};
use vanish_client::composer::{
    self as logic, FileKind, Intake, NewFile, Prepared, ServerPlace, Unsent,
};
use vanish_client::contracts::ChatAttachment;
use vanish_client::{ChatKey, CommandError, Id, Phase};

use super::state::{Shared, Stale, Target, keep_running, now};
use super::types::{ComposerAttachment, ComposerAttachmentKind, ComposerAttachmentState};
use crate::live::{self, Kept};

thread_local! {
    /// What all composers hold unsent. Only acknowledged revisions are safe on disk.
    static KEPT: RefCell<Option<logic::Kept>> = const { RefCell::new(None) };
    static WRITER: Rc<Mutex<()>> = Rc::default();
    static SAVES: RefCell<Saves> = RefCell::default();
    static READY: watch::Sender<Option<Result<(), String>>> = watch::Sender::new(None);
}

#[derive(Default)]
struct Saves {
    revision: u64,
    saved: u64,
    scheduled: bool,
}

impl Saves {
    fn dirty(&self) -> bool {
        self.saved != self.revision
    }

    fn schedule(&mut self) -> bool {
        if self.scheduled || !self.dirty() {
            return false;
        }
        self.scheduled = true;
        true
    }

    fn acknowledge(&mut self, revision: u64) {
        self.saved = self.saved.max(revision);
    }
}

/// A proposed send must not appear in another composer's write if its own write fails.
fn proposed(kept: &logic::Kept, stage: Option<(&str, &logic::PendingSend)>) -> logic::Kept {
    let mut snapshot = kept.clone();
    if let Some((name, pending)) = stage {
        snapshot.entry(name.to_owned()).or_default().pending = Some(pending.clone());
    }
    snapshot
}

/// The writer lock covers the disk acknowledgement too. A full client queue has not
/// admitted anything, so retry briefly with the latest snapshot, then let the user retry.
async fn write_snapshot(stage: Option<(&str, &logic::PendingSend)>) -> Result<u64, String> {
    let mut backoff = [16, 64].into_iter();
    loop {
        let revision = SAVES.with_borrow(|saves| saves.revision);
        let kept = KEPT
            .with_borrow(|current| current.as_ref().map(|all| proposed(all, stage)))
            .ok_or("Drafts have not loaded yet.")?;
        let client = super::client()?;
        let write = logic::write_kept(&client, folder()?, kept);
        drop(client);
        match write.await {
            Ok(()) => return Ok(revision),
            Err(error) => {
                if matches!(error, CommandError::Busy)
                    && let Some(delay) = backoff.next()
                {
                    timer(Duration::from_millis(delay)).await;
                    continue;
                }
                return Err(logic::error_text(&error));
            }
        }
    }
}

fn acknowledge(revision: u64) {
    let clean = SAVES.with_borrow_mut(|saves| {
        saves.acknowledge(revision);
        !saves.dirty()
    });
    if clean {
        super::journal_problem(None);
    }
}

pub async fn flush() -> Result<(), String> {
    let writer = WRITER.with(Rc::clone);
    let _guard = writer.lock().await;
    if !SAVES.with_borrow(Saves::dirty) {
        return Ok(());
    }
    match write_snapshot(None).await {
        Ok(revision) => {
            acknowledge(revision);
            Ok(())
        }
        Err(problem) => {
            super::journal_problem(Some(problem.clone()));
            Err(problem)
        }
    }
}

fn schedule() {
    if !SAVES.with_borrow_mut(Saves::schedule) {
        return;
    }
    keep_running(async {
        loop {
            let result = flush().await;
            if result.is_err() || !SAVES.with_borrow(Saves::dirty) {
                SAVES.with_borrow_mut(|saves| saves.scheduled = false);
                break;
            }
        }
    });
}

/// A cold composer must not move or send a draft before its files have been read.
pub async fn ready() -> Result<(), String> {
    if KEPT.with_borrow(Option::is_some) {
        return Ok(());
    }
    let client = super::client()?;
    super::start(&client);
    drop(client);
    let mut loading = READY.with(watch::Sender::subscribe);
    let result = loading
        .wait_for(Option::is_some)
        .await
        .map_err(|_| "Draft loading stopped.")?;
    result
        .clone()
        .unwrap_or_else(|| Err("Draft loading stopped.".to_owned()))
}

pub fn loaded(result: Result<(), String>) {
    let _ = READY.with(|ready| ready.send_replace(Some(result)));
}

pub fn loading() {
    let _ = READY.with(|ready| ready.send_replace(None));
}

/// The server deletes an upload that no message used after a day.
const UPLOAD_LASTS: i64 = 23 * 60 * 60 * 1000;

pub enum Stage {
    Preparing(logic::Preparing),
    /// On its way, or waiting for the connection.
    Uploading(u8),
    Ready {
        stored: Arc<ChatAttachment>,
        at: i64,
    },
    Failed(String),
}

/// One file of the message.
pub struct Item {
    pub id: Id,
    name: String,
    pub prepared: Option<Prepared>,
    pub stage: Stage,
    /// Dropping it ends the upload.
    work: Option<Kept<()>>,
    /// The server has, or may already have, a message using this upload. Do not delete it.
    held: bool,
}

impl Item {
    pub(super) fn selection_id(&self, deferred: bool) -> Result<&str, &'static str> {
        match &self.prepared {
            Some(file) => Ok(&file.id),
            None if deferred && matches!(self.stage, Stage::Preparing(_)) => Ok(&self.id),
            None => Err("An attachment is no longer ready. Check the message and try again."),
        }
    }

    fn new(prepared: Prepared) -> Self {
        Self {
            id: vanish_client::new_id(),
            name: prepared.name.clone(),
            prepared: Some(prepared),
            stage: Stage::Uploading(0),
            work: None,
            held: false,
        }
    }

    /// A file of a message that waits.
    fn of_message(attachment: ChatAttachment) -> Self {
        Self {
            id: vanish_client::new_id(),
            name: String::new(),
            prepared: None,
            stage: Stage::Ready {
                stored: Arc::new(attachment),
                at: i64::MAX,
            },
            work: None,
            held: true,
        }
    }

    fn stop(&mut self) {
        if let Some(work) = self.work.take() {
            work.cancel();
        }
    }

    fn view(&self) -> ComposerAttachment {
        if let (true, Stage::Ready { stored, .. }) = (self.held, &self.stage)
            && self.prepared.is_none()
            && let Some(view) = super::types::stored((**stored).clone())
        {
            return ComposerAttachment {
                id: self.id.to_string(),
                ..view
            };
        }
        let prepared = self.prepared.as_ref();
        let image = prepared.is_some_and(|file| file.kind == FileKind::Image);
        let (state, progress, problem) = match &self.stage {
            Stage::Preparing(_) => (ComposerAttachmentState::Preparing, None, None),
            Stage::Uploading(percent) => (
                ComposerAttachmentState::Uploading,
                Some(u32::from(*percent)),
                None,
            ),
            Stage::Ready { .. } => (ComposerAttachmentState::Ready, None, None),
            Stage::Failed(why) => (ComposerAttachmentState::Failed, None, Some(why.clone())),
        };
        #[allow(clippy::cast_precision_loss)]
        let size_bytes = prepared.map_or(0, |file| file.size) as f64;
        ComposerAttachment {
            id: self.id.to_string(),
            prepared_id: prepared.map(|file| file.id.clone()),
            name: prepared.map_or_else(|| self.name.clone(), |file| file.name.clone()),
            kind: if image {
                ComposerAttachmentKind::Image
            } else {
                ComposerAttachmentKind::File
            },
            size_bytes,
            // What the app itself can show.
            preview: prepared
                .filter(|file| {
                    image || file.mime.starts_with("video/") || file.mime.starts_with("audio/")
                })
                .map(|file| address(&file.path)),
            text: prepared.is_some_and(Prepared::may_be_text),
            state,
            progress,
            problem,
        }
    }
}

/// The folder of the composer's own files.
pub fn folder() -> Result<PathBuf, String> {
    crate::folder(nsh_core::data_dir())
        .map(|dir| dir.join("composer"))
        .ok_or_else(|| "This computer has no folder for the app's files.".to_owned())
}

pub fn files_folder() -> Result<PathBuf, String> {
    folder().map(|dir| dir.join("files"))
}

/// A path as an address for `Image`.
fn address(path: &Path) -> String {
    use std::fmt::Write;
    let path = path.to_string_lossy().replace('\\', "/");
    let mut address = "file://".to_owned();
    if !path.starts_with('/') {
        address.push('/');
    }
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/:-_.~".contains(&byte) {
            address.push(char::from(byte));
        } else {
            // Writing to a String cannot fail.
            let _ = write!(address, "%{byte:02X}");
        }
    }
    address
}

/// Gives the composers what an earlier run kept for them.
pub fn restore(kept: logic::Kept, changed: bool) {
    KEPT.set(Some(kept));
    if changed {
        SAVES.with_borrow_mut(|saves| saves.revision += 1);
        schedule();
    }
    for shared in Shared::all() {
        shared.take_kept();
        // What was attached or chosen before that was read.
        shared.keep();
        if shared.slot.is_none() {
            shared.reread(Stale::ALL);
        }
    }
}

fn of_chat(chat: &ChatKey) -> Rc<Shared> {
    Shared::of(Target {
        server: chat.server.clone(),
        thread: Some(chat.thread.clone()),
        project: None,
    })
}

/// Whether a chat's composer can take more files.
pub fn has_room(chat: &ChatKey, files: usize) -> bool {
    let held = of_chat(chat).local.borrow().items.len();
    held + files <= logic::MAX_ATTACHMENTS
}

/// Puts the files of a message that was taken back into its chat's composer.
pub fn give_back(chat: &ChatKey, files: Vec<Prepared>) {
    of_chat(chat).add(files);
}

impl Shared {
    fn show_attachments(&self) {
        self.publish_attachments();
        self.keep();
    }

    pub(super) fn publish_attachments(&self) {
        let Some(parts) = self.visible() else { return };
        let items = self.local.borrow().items.iter().map(Item::view).collect();
        parts.attachments.set(items);
    }

    /// Its name on disk.
    pub(super) fn name(&self) -> String {
        let target = &self.target;
        let place = match (&target.thread, &target.project) {
            (Some(thread), _) => format!("{}/{thread}", target.server),
            (None, Some(project)) => format!("{}/new/{project}", target.server),
            (None, None) => format!("{}/new", target.server),
        };
        match &self.slot {
            Some(slot) => format!("{place}#{slot}"),
            None => place,
        }
    }

    /// Takes over what an earlier run kept for this composer.
    pub fn take_kept(self: &Rc<Self>) {
        let name = self.name();
        let kept = KEPT.with_borrow(|kept| kept.as_ref()?.get(&name).cloned());
        let Some(unsent) = kept else { return };
        self.local.borrow_mut().choose_again(&unsent);
        if !unsent.files.is_empty() {
            self.add(unsent.files);
        }
    }

    /// A message on its way still has its files.
    fn snapshot(&self) {
        let unsent = {
            let local = self.local.borrow();
            let items = local.items.iter().filter_map(|item| item.prepared.clone());
            let files = local.leaving.iter().cloned().chain(items).collect();
            if self.target.thread.is_none() {
                local.unsent(files)
            } else {
                Unsent {
                    files,
                    pending: local.pending.clone(),
                    ..Unsent::default()
                }
            }
        };
        let name = self.name();
        KEPT.with_borrow_mut(|kept| {
            let Some(all) = kept.as_mut() else {
                return;
            };
            if all.get(&name).unwrap_or(&Unsent::default()) == &unsent {
                return;
            }
            if unsent == Unsent::default() {
                all.remove(&name);
            } else {
                all.insert(name, unsent);
            }
            SAVES.with_borrow_mut(|saves| saves.revision += 1);
        });
    }

    pub async fn persist(&self) -> Result<(), String> {
        self.snapshot();
        flush().await
    }

    pub async fn stage_pending(&self, mut pending: logic::PendingSend) -> Result<(), String> {
        let writer = WRITER.with(Rc::clone);
        let _guard = writer.lock().await;
        self.snapshot();
        let name = self.name();
        let written = write_snapshot(Some((&name, &pending))).await?;
        let current = SAVES.with_borrow(|saves| saves.revision == written);
        let staged_inputs = pending.preparing.len();
        pending.preparing.retain(|input| {
            self.local
                .borrow()
                .items
                .iter()
                .any(|item| *item.id == *input.id && matches!(item.stage, Stage::Preparing(_)))
        });
        let current = current && staged_inputs == pending.preparing.len();
        self.local.borrow_mut().pending = Some(pending);
        self.snapshot();
        // A file or choice may have changed while the proposed send was on its way.
        if current {
            acknowledge(SAVES.with_borrow(|saves| saves.revision));
        } else {
            acknowledge(written);
            schedule();
        }
        Ok(())
    }

    pub fn keep(&self) {
        self.snapshot();
        schedule();
    }

    fn connected(&self) -> bool {
        live::client()
            .and_then(|client| client.server(&self.target.server))
            .is_some_and(|server| server.connection.phase == Phase::Connected)
    }

    fn place(&self) -> ServerPlace {
        let server = live::client().and_then(|client| client.server(&self.target.server));
        if server.is_some_and(|server| server.this_machine) {
            ServerPlace::ThisComputer
        } else {
            ServerPlace::Elsewhere
        }
    }

    /// Attaches files. Gives links to those that stay where they are.
    pub async fn attach(
        self: Rc<Self>,
        files: Vec<NewFile>,
        resize: bool,
    ) -> Result<String, String> {
        ready().await?;
        let folder = files_folder()?;
        let client = live::client().ok_or("Not connected to a server.")?;
        let room = logic::MAX_ATTACHMENTS.saturating_sub(self.local.borrow().items.len());
        if files.len() > room {
            return Err(format!(
                "You can attach up to {} files per message.",
                logic::MAX_ATTACHMENTS
            ));
        }
        let place = self.place();
        let mut waiting = Vec::with_capacity(files.len());
        for file in files {
            let id = vanish_client::new_id();
            let name = match &file {
                NewFile::Bytes { name, .. } => name.clone(),
                NewFile::Path(path) => path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            };
            let source = Arc::new(file);
            self.local.borrow_mut().items.push(Item {
                id: id.clone(),
                name,
                prepared: None,
                stage: Stage::Preparing(logic::Preparing {
                    id: id.to_string(),
                    source: source.clone(),
                    place,
                    resize,
                }),
                work: None,
                held: false,
            });
            waiting.push((
                id,
                logic::prepare(&client, folder.clone(), source, place, resize),
            ));
        }
        // Not held while waiting: the app may stop its client meanwhile.
        drop(client);
        self.show_attachments();
        let mut links = Vec::new();
        let mut problems = Vec::new();
        for (id, reply) in waiting {
            match reply.await {
                Ok(Intake::Attached(prepared)) => {
                    if let Err(problem) = self.take_in(&id, prepared) {
                        problems.push((id, problem));
                    }
                }
                Ok(Intake::Linked(link)) => {
                    self.forget(&id);
                    links.push(link);
                }
                Err(error) => problems.push((id, logic::error_text(&error))),
            }
        }
        if links.is_empty() && !problems.is_empty() {
            for (id, _) in &problems {
                self.forget(id);
            }
            self.show_attachments();
            let mut said: Vec<String> = problems.into_iter().map(|(_, problem)| problem).collect();
            said.dedup();
            return Err(said.join(" "));
        }
        // The links have to go into the text, so what failed is told where the files are.
        for (id, problem) in problems {
            self.set_stage(&id, Stage::Failed(problem));
        }
        self.show_attachments();
        self.persist().await?;
        Ok(links.join(" "))
    }

    /// Puts a file that was read in its place and uploads it.
    fn take_in(self: &Rc<Self>, id: &Id, mut prepared: Prepared) -> Result<(), String> {
        // The selection existed before decoding or resizing. Keep that identity across restart.
        prepared.id = id.to_string();
        let refused = {
            let mut local = self.local.borrow_mut();
            local.finished_input(id);
            let others = local.items.iter().filter(|item| item.id != *id);
            let files: Vec<&Prepared> = others.filter_map(|item| item.prepared.as_ref()).collect();
            let pictures: u64 = files
                .iter()
                .filter(|file| file.kind == FileKind::Image)
                .map(|file| file.size)
                .sum();
            let gone = local.items.iter().all(|item| item.id != *id);
            if gone || files.iter().any(|file| file.same_as(&prepared)) {
                // Attached twice, or removed meanwhile.
                local.items.retain(|item| item.id != *id);
                Some(None)
            } else if prepared.kind == FileKind::Image
                && pictures + prepared.size > logic::MAX_PICTURES
            {
                Some(Some(format!(
                    "'{}' is too much: the pictures of a message can have up to {} MB together.",
                    prepared.name,
                    logic::MAX_PICTURES / (1024 * 1024)
                )))
            } else {
                None
            }
        };
        if let Some(problem) = refused {
            discard(&prepared);
            return problem.map_or(Ok(()), Err);
        }
        if let Some(item) = self
            .local
            .borrow_mut()
            .items
            .iter_mut()
            .find(|item| item.id == *id)
        {
            item.prepared = Some(prepared);
            item.stage = Stage::Uploading(0);
        }
        self.upload(id);
        self.show_attachments();
        Ok(())
    }

    fn set_stage(&self, id: &Id, stage: Stage) {
        let mut local = self.local.borrow_mut();
        if let Some(item) = local.items.iter_mut().find(|item| item.id == *id) {
            item.stage = stage;
        }
    }

    fn forget(&self, id: &Id) {
        let mut local = self.local.borrow_mut();
        local.finished_input(id);
        local.items.retain(|item| item.id != *id);
    }

    fn upload(self: &Rc<Self>, id: &Id) {
        if !self.connected() {
            return;
        }
        let Some(client) = live::client() else { return };
        let file = {
            let local = self.local.borrow();
            let item = local.items.iter().find(|item| item.id == *id);
            item.and_then(|item| item.prepared.clone())
        };
        let Some(file) = file else { return };
        let mut upload = logic::upload(&client, self.target.server.clone(), file);
        let shared = Rc::clone(self);
        let own = id.clone();
        let work = keep_running(async move {
            let mut progress = upload.progress.clone();
            let told = Rc::clone(&shared);
            let shown = own.clone();
            let progress = keep_running(async move {
                while progress.changed().await.is_ok() {
                    let percent = *progress.borrow_and_update();
                    told.set_stage(&shown, Stage::Uploading(percent));
                    told.publish_attachments();
                }
            });
            // The reply is dropped, and the upload ended, with this task.
            let result = (&mut upload.reply).await;
            progress.cancel();
            let stage = match result {
                Ok(stored) => Stage::Ready {
                    stored: Arc::new(stored),
                    at: now(),
                },
                // It goes on when the connection is back.
                Err(_) if !shared.connected() => Stage::Uploading(0),
                Err(error) => Stage::Failed(logic::error_text(&error)),
            };
            shared.set_stage(&own, stage);
            shared.finished(&own);
            shared.publish_attachments();
        });
        let mut local = self.local.borrow_mut();
        if let Some(item) = local.items.iter_mut().find(|item| item.id == *id) {
            item.stop();
            item.work = Some(work);
        } else {
            work.cancel();
        }
    }

    fn finished(&self, id: &Id) {
        let mut local = self.local.borrow_mut();
        if let Some(item) = local.items.iter_mut().find(|item| item.id == *id) {
            item.work = None;
        }
    }

    /// Uploads what waited for the connection.
    pub fn go_on_uploading(self: &Rc<Self>) {
        let waiting: Vec<Id> = {
            let local = self.local.borrow();
            let idle = local
                .items
                .iter()
                .filter(|item| matches!(item.stage, Stage::Uploading(_)) && item.work.is_none());
            idle.map(|item| item.id.clone()).collect()
        };
        for id in waiting {
            self.upload(&id);
        }
    }

    /// Forgets all files.
    pub fn drop_files(&self) {
        self.local.borrow_mut().pending = None;
        let items = std::mem::take(&mut self.local.borrow_mut().items);
        for item in items {
            self.let_go(item, Keep::Nothing);
        }
        self.show_attachments();
    }

    pub fn detach(&self, id: &str) {
        let item = {
            let mut local = self.local.borrow_mut();
            local.finished_input(id);
            let at = local.items.iter().position(|item| *item.id == *id);
            at.map(|at| local.items.remove(at))
        };
        if let Some(item) = item {
            self.let_go(item, Keep::Nothing);
            self.show_attachments();
        }
    }

    pub fn retry(self: &Rc<Self>, id: &str) {
        let read = {
            let local = self.local.borrow();
            let mut items = local.items.iter();
            items.any(|item| *item.id == *id && item.prepared.is_some())
        };
        if read {
            let id: Id = id.into();
            self.set_stage(&id, Stage::Uploading(0));
            self.upload(&id);
            self.show_attachments();
        }
    }

    /// Reads a file to look at.
    pub fn file_text(&self, id: &str) -> Result<logic::Reply<logic::FileText>, String> {
        let client = live::client().ok_or("Not connected to a server.")?;
        let local = self.local.borrow();
        let mut items = local.items.iter();
        let item = items.find(|item| *item.id == *id);
        let file = item.and_then(|item| item.prepared.as_ref());
        let path = file.ok_or("The file is no longer here.")?.path.clone();
        Ok(logic::file_text(&client, path))
    }

    /// Ends what still runs for a file and removes the copies nobody needs.
    fn let_go(&self, mut item: Item, keep: Keep) {
        item.stop();
        if item.held {
            if keep == Keep::Nothing
                && let Some(file) = item.prepared
            {
                // Removed from the field while an edit may have claimed its upload.
                self.retire(vec![file]);
            }
            return;
        }
        let Some(client) = live::client() else { return };
        if let Stage::Ready { stored, .. } = &item.stage {
            logic::remove_upload(&client, self.target.server.clone(), stored);
        }
        if keep == Keep::Nothing
            && let Some(prepared) = &item.prepared
        {
            logic::discard(&client, prepared);
        }
    }

    /// Starts with the files of a message that waits, in place of what is there.
    pub fn start_with(&self, files: Vec<ChatAttachment>) {
        let old = std::mem::take(&mut self.local.borrow_mut().items);
        for item in old {
            self.let_go(item, Keep::Nothing);
        }
        self.local.borrow_mut().items = files.into_iter().map(Item::of_message).collect();
        self.show_attachments();
    }

    fn file_ids(&self) -> Vec<String> {
        self.local
            .borrow()
            .items
            .iter()
            .map(|item| item.id.to_string())
            .collect()
    }

    fn ready_to_send(self: &Rc<Self>, ids: &[String]) -> Result<(), String> {
        let late: Vec<Id> = {
            let local = self.local.borrow();
            let mine = local
                .items
                .iter()
                .filter(|item| ids.iter().any(|id| **id == *item.id));
            if mine.clone().count() != ids.len() {
                return Err("The attachments changed. Check them and send again.".to_owned());
            }
            let mut late = Vec::new();
            for item in mine {
                match &item.stage {
                    Stage::Ready { at, .. } if now() - at < UPLOAD_LASTS => {}
                    Stage::Ready { .. } => late.push(item.id.clone()),
                    Stage::Failed(_) => {
                        return Err("An upload failed. Try it again or remove it.".to_owned());
                    }
                    _ => return Err("The files are still on their way.".to_owned()),
                }
            }
            late
        };
        if !late.is_empty() {
            for id in &late {
                self.retry(id);
            }
            return Err(
                "The server no longer has the files, so they are uploaded again. Send once they are ready."
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// Takes all files out to send them.
    pub fn take_all(self: &Rc<Self>) -> Result<Taken, String> {
        self.take_for_sending(&self.file_ids())
    }

    /// Takes the files of a message out of the composer.
    pub fn take_for_sending(self: &Rc<Self>, ids: &[String]) -> Result<Taken, String> {
        self.ready_to_send(ids)?;
        let mut local = self.local.borrow_mut();
        let (taken, left): (Vec<Item>, Vec<Item>) = std::mem::take(&mut local.items)
            .into_iter()
            .partition(|item| ids.iter().any(|id| **id == *item.id));
        local.items = left;
        let taken = Taken(taken);
        local.leaving.extend(taken.files());
        drop(local);
        self.show_attachments();
        Ok(taken)
    }

    fn has_left(&self, taken: &Taken) {
        let mut local = self.local.borrow_mut();
        let files = &mut local.leaving;
        files.retain(|file| {
            let mut gone = taken.0.iter().filter_map(|item| item.prepared.as_ref());
            !gone.any(|gone| gone.id == file.id)
        });
    }

    /// The message did not go out: its files are back.
    pub fn give_back(&self, taken: Taken) {
        self.has_left(&taken);
        self.local.borrow_mut().items.splice(0..0, taken.0);
        self.show_attachments();
    }

    /// A queued message stays editable, with its local file copies still in the draft.
    pub fn edit_files(self: &Rc<Self>) -> Result<(Vec<ChatAttachment>, EditFiles), String> {
        self.ready_to_send(&self.file_ids())?;
        EditFiles::submit(&mut self.local.borrow_mut().items)
    }

    pub fn finish_edit(&self, sent: EditFiles, outcome: &Result<(), CommandError>) {
        let files = sent.finish(&mut self.local.borrow_mut().items, outcome);
        self.publish_attachments();
        self.retire(files);
    }

    /// Takes every file out to put it aside.
    pub fn take_for_stash(&self) -> Result<Taken, String> {
        let mut local = self.local.borrow_mut();
        if local.items.iter().any(|item| item.held) {
            return Err("The files of a waiting message stay with it.".to_owned());
        }
        if local.items.iter().any(|item| item.prepared.is_none()) {
            return Err("Wait until the files are read.".to_owned());
        }
        let taken = Taken(std::mem::take(&mut local.items));
        local.leaving.extend(taken.files());
        drop(local);
        self.show_attachments();
        Ok(taken)
    }

    /// Adds files that were read before.
    pub fn add(self: &Rc<Self>, files: Vec<Prepared>) {
        for file in files {
            let item = Item::new(file);
            let id = item.id.clone();
            self.local.borrow_mut().items.push(item);
            self.upload(&id);
        }
        self.show_attachments();
    }

    /// A retry after a failed field save may find some or all of these copies in the journal.
    pub fn restore_stashed(self: &Rc<Self>, mut files: Vec<Prepared>) -> Result<(), String> {
        let local = self.local.borrow();
        files.retain(|file| {
            !local.items.iter().any(|item| {
                item.prepared
                    .as_ref()
                    .is_some_and(|kept| kept.id == file.id)
            })
        });
        let pictures: u64 = local
            .items
            .iter()
            .filter_map(|item| item.prepared.as_ref())
            .chain(&files)
            .filter(|file| file.kind == FileKind::Image)
            .map(|file| file.size)
            .sum();
        if local.items.len() + files.len() > logic::MAX_ATTACHMENTS
            || pictures > logic::MAX_PICTURES
        {
            return Err("The draft and prompt have too many attachments together. The prompt is still in the stash.".into());
        }
        drop(local);
        self.add(files);
        Ok(())
    }

    /// Moves the files to the composer of another machine.
    pub fn can_move_files(&self, to: &Self) -> Result<(), String> {
        let from = self.local.borrow();
        let there = to.local.borrow();
        if !from.leaving.is_empty() || !there.leaving.is_empty() {
            return Err("A message is still being sent. Try again when it finishes.".to_owned());
        }
        if from.items.iter().any(|item| item.prepared.is_none()) {
            return Err(
                "Some files are still local. Wait for them to finish preparing and try again."
                    .to_owned(),
            );
        }
        let pictures: u64 = from
            .items
            .iter()
            .chain(&there.items)
            .filter_map(|item| item.prepared.as_ref())
            .filter(|file| file.kind == FileKind::Image)
            .map(|file| file.size)
            .sum();
        if from.items.len() + there.items.len() > logic::MAX_ATTACHMENTS
            || pictures > logic::MAX_PICTURES
        {
            return Err(
                "The two drafts have too many attachments together. The files are still here."
                    .to_owned(),
            );
        }
        Ok(())
    }

    pub fn move_files(self: &Rc<Self>, to: &Rc<Self>) {
        let items = std::mem::take(&mut self.local.borrow_mut().items);
        let mut files = Vec::with_capacity(items.len());
        for item in items {
            files.extend(item.prepared.clone());
            self.let_go(item, Keep::Files);
        }
        // The next snapshot must contain both sides of the move.
        self.snapshot();
        to.add(files);
        self.show_attachments();
    }

    /// A confirmed delivery owns the server uploads. Retire only its local prepared copies.
    pub fn confirmed(&self, files: &[String]) {
        let mut delivered = Vec::new();
        let mut local = self.local.borrow_mut();
        local.items.retain_mut(|item| {
            if !item
                .prepared
                .as_ref()
                .is_some_and(|file| files.contains(&file.id))
            {
                return true;
            }
            item.stop();
            delivered.extend(item.prepared.take());
            false
        });
        drop(local);
        self.publish_attachments();
        self.retire(delivered);
    }

    /// Forgets the files of a message that went out, or was put aside.
    pub fn release(&self, taken: Taken, sent: bool) {
        self.has_left(&taken);
        if sent {
            self.retire(taken.files());
            return;
        }
        self.keep();
        for item in taken.0 {
            self.let_go(item, Keep::Nothing);
        }
    }

    /// A crash before the receipt reaches disk must leave the journal's file copies usable.
    fn retire(&self, files: Vec<Prepared>) {
        if files.is_empty() {
            self.keep();
            return;
        }
        self.snapshot();
        keep_running(async move {
            if flush().await.is_ok() {
                for file in files {
                    discard(&file);
                }
            }
        });
    }
}

/// Only newly uploaded files need a change of ownership. Their stable chip IDs let the
/// receipt ignore removed chips, their replacements and anything attached since submission.
pub struct EditFiles(Vec<(Id, bool)>);

impl EditFiles {
    fn submit(items: &mut [Item]) -> Result<(Vec<ChatAttachment>, Self), String> {
        let attachments = items
            .iter()
            .map(|item| match &item.stage {
                Stage::Ready { stored, .. } => Ok((**stored).clone()),
                _ => Err("The files are still on their way.".to_owned()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let submitted = items
            .iter_mut()
            .filter(|item| item.prepared.is_some())
            .map(|item| (item.id.clone(), std::mem::replace(&mut item.held, true)))
            .collect();
        Ok((attachments, Self(submitted)))
    }

    fn finish(self, items: &mut [Item], outcome: &Result<(), CommandError>) -> Vec<Prepared> {
        let mut retired = Vec::new();
        for (id, was_held) in self.0 {
            let Some(item) = items.iter_mut().find(|item| item.id == id) else {
                continue;
            };
            match outcome {
                Ok(()) => {
                    retired.extend(item.prepared.take());
                    if let Stage::Ready { at, .. } = &mut item.stage {
                        *at = i64::MAX;
                    }
                }
                Err(
                    CommandError::Busy
                    | CommandError::NotConnected(_)
                    | CommandError::Refused { .. },
                ) => {
                    item.held = was_held;
                }
                // The user can retry with the local copy. The server may already need the upload.
                Err(_) => {}
            }
        }
        retired
    }
}

#[derive(PartialEq)]
enum Keep {
    Nothing,
    /// The local copies are still needed.
    Files,
}

/// Files that are no longer in the composer.
pub struct Taken(Vec<Item>);

impl Taken {
    pub fn stored(&self) -> Vec<ChatAttachment> {
        let ready = self.0.iter().filter_map(|item| match &item.stage {
            Stage::Ready { stored, .. } => Some((**stored).clone()),
            _ => None,
        });
        ready.collect()
    }

    pub fn files(&self) -> Vec<Prepared> {
        self.0
            .iter()
            .filter_map(|item| item.prepared.clone())
            .collect()
    }

    pub fn first_name(&self) -> Option<String> {
        self.files().first().map(|file| file.name.clone())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn discard(prepared: &Prepared) {
    if let Some(client) = live::client() {
        logic::discard(&client, prepared);
    }
}

#[cfg(test)]
mod tests {
    use super::super::state::{Local, Target};
    use super::*;

    fn file(id: &str) -> ChatAttachment {
        ChatAttachment::File(vanish_client::contracts::ChatFileAttachment {
            id: id.into(),
            name: "queue.log".into(),
            mime_type: "text/plain".into(),
            size_bytes: 12,
            source: None,
        })
    }

    fn uploaded(id: &str) -> Item {
        let mut item = Item::new(Prepared {
            id: id.into(),
            name: "queue.log".into(),
            kind: FileKind::File,
            mime: "text/plain".into(),
            path: "a folder/queue.log".into(),
            owned: true,
            size: 12,
            digest: None,
            window: None,
        });
        item.stage = Stage::Ready {
            stored: Arc::new(file(id)),
            at: now(),
        };
        item
    }

    #[test]
    fn files_come_back_to_a_closed_chat_and_its_answer_keeps_its_own_files() {
        let key = ChatKey {
            server: vanish_client::ServerKey::new("home"),
            thread: "away".into(),
        };
        let chat = of_chat(&key);
        chat.enter();
        let answer = || {
            Shared::at(
                Target {
                    server: key.server.clone(),
                    thread: Some(key.thread.clone()),
                    project: None,
                },
                Some("answer".into()),
            )
        };
        answer().start_with(vec![file("waiting")]);
        chat.leave();
        drop(chat);
        let mut prepared = uploaded("mine").prepared.unwrap();
        prepared.owned = false;
        give_back(&key, vec![prepared]);
        assert!(!has_room(&key, logic::MAX_ATTACHMENTS));
        let chat = of_chat(&key);
        let slot = answer();
        chat.enter();
        slot.enter();
        let files = chat.parts().attachments.now();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].prepared_id.as_deref(), Some("mine"));
        assert_eq!(slot.parts().attachments.now().len(), 1);
        assert!(slot.local.borrow().items[0].held);
        assert!(slot.local.borrow().items[0].prepared.is_none());
        chat.start_with(Vec::new());
        slot.start_with(Vec::new());
        chat.leave();
        slot.leave();
    }

    #[test]
    fn selection_survives_preparation_and_another_set_of_chip_handles() {
        let draft = Shared::of(Target {
            server: vanish_client::ServerKey::new("local"),
            thread: Some("prepared".into()),
            project: None,
        });
        let id = vanish_client::new_id();
        let chip = Item {
            id: id.clone(),
            name: "queue.log".into(),
            prepared: None,
            stage: Stage::Preparing(logic::Preparing {
                id: id.to_string(),
                source: Arc::new(NewFile::Path("a folder/queue.log".into())),
                place: ServerPlace::Elsewhere,
                resize: false,
            }),
            work: None,
            held: false,
        };
        assert!(chip.selection_id(false).is_err());
        let selection = chip.selection_id(true).unwrap().to_owned();
        draft.local.borrow_mut().items.push(chip);
        draft
            .take_in(&id, uploaded("decoded").prepared.unwrap())
            .unwrap();
        let local = draft.local.borrow();
        let prepared = &local.items[0];
        assert_eq!(prepared.selection_id(false).unwrap(), selection);
        let reopened = Item::new(prepared.prepared.clone().unwrap());
        assert_ne!(reopened.id, id);
        assert_eq!(reopened.selection_id(false).unwrap(), selection);
        assert_ne!(
            uploaded("replacement").selection_id(false).unwrap(),
            selection
        );
    }

    #[test]
    fn discard_moves_the_failed_attempt_until_undo_or_forget() {
        let server = vanish_client::ServerKey::new("local");
        let draft = Shared::of(Target {
            server: server.clone(),
            thread: Some("receipt".into()),
            project: None,
        });
        let away = Shared::of(Target {
            server,
            thread: None,
            project: Some("#discarded-test".into()),
        });
        let pending = logic::PendingSend {
            preparing: vec![],
            intent: None,
            id: "sent".into(),
            text: "Review".into(),
            contexts: serde_json::json!([]),
            files: vec![],
            destinations: Vec::new(),
            restored: true,
        };
        draft.local.borrow_mut().pending = Some(pending.clone());
        draft.hand_over(&away).unwrap();
        assert!(draft.local.borrow().pending.is_none());
        assert_eq!(away.local.borrow().pending.as_ref(), Some(&pending));
        away.hand_over(&draft).unwrap();
        assert_eq!(draft.local.borrow().pending.as_ref(), Some(&pending));
        draft.hand_over(&away).unwrap();
        away.drop_files();
        assert!(draft.local.borrow().pending.is_none());
        assert!(away.local.borrow().pending.is_none());
    }

    #[test]
    fn a_late_receipt_retires_only_the_unchanged_restored_draft() {
        let receipt = logic::PendingSend {
            preparing: vec![],
            intent: None,
            id: "sent".into(),
            text: "Review".into(),
            contexts: serde_json::json!([]),
            files: vec!["a".into()],
            destinations: Vec::new(),
            restored: true,
        };
        for (unchanged, items) in [
            (true, vec![uploaded("b")]),
            (true, vec![uploaded("a"), uploaded("b")]),
            (true, vec![Item::of_message(file("a"))]),
            (true, vec![]),
            (false, vec![uploaded("a")]),
        ] {
            let mut local = Local::default();
            local.items.extend(items);
            local.pending = Some(receipt.clone());
            let before: Vec<_> = local.items.iter().map(Item::view).collect();
            assert!(local.take_restored_receipt("sent", unchanged).is_none());
            assert!(local.pending.is_none());
            assert_eq!(
                local.items.iter().map(Item::view).collect::<Vec<_>>(),
                before
            );
        }

        let mut local = Local::default();
        local.items.push(uploaded("a"));
        local.pending = Some(receipt.clone());
        assert!(local.take_restored_receipt("stale", true).is_none());
        assert_eq!(
            local.take_restored_receipt("sent", true),
            Some(receipt.files)
        );
        assert!(local.take_restored_receipt("sent", true).is_none());
    }

    #[test]
    fn saving_a_queued_edit_keeps_chips_removable_and_does_not_claim_a_later_replacement() {
        let mut items = vec![
            Item::of_message(file("old")),
            uploaded("kept"),
            uploaded("removed"),
        ];
        let before: Vec<_> = items.iter().map(Item::view).collect();
        let (sent, edit) = EditFiles::submit(&mut items).unwrap();
        assert_eq!(sent, [file("old"), file("kept"), file("removed")]);
        assert_eq!(items.iter().map(Item::view).collect::<Vec<_>>(), before);
        assert!(items.remove(2).held);
        items.push(uploaded("replacement"));
        let later = items[2].view();
        let retired = edit.finish(&mut items, &Ok(()));
        assert_eq!(retired.len(), 1);
        assert_eq!(retired[0].id, "kept");
        assert_eq!(items.len(), 3);
        assert!(items[0].held && items[1].held && !items[2].held);
        assert_eq!(items[1].view().id, before[1].id);
        assert!(items[1].prepared.is_none());
        assert_eq!(items[2].view(), later);
    }

    #[test]
    fn a_failed_queued_edit_keeps_the_current_draft_and_protects_unconfirmed_uploads() {
        for error in [CommandError::Busy, CommandError::ConnectionLost] {
            let mut items = vec![uploaded("kept"), uploaded("removed")];
            let (_, edit) = EditFiles::submit(&mut items).unwrap();
            assert!(items.remove(1).held);
            items.push(uploaded("added"));
            let before: Vec<_> = items.iter().map(Item::view).collect();
            let uncertain = error == CommandError::ConnectionLost;
            assert!(edit.finish(&mut items, &Err(error)).is_empty());
            assert_eq!(items.iter().map(Item::view).collect::<Vec<_>>(), before);
            assert_eq!(items[0].held, uncertain);
            assert!(!items[1].held);
            assert!(items.iter().all(|item| item.prepared.is_some()));
            let (retry, _) = EditFiles::submit(&mut items).unwrap();
            assert_eq!(retry, [file("kept"), file("added")]);
        }
    }

    #[test]
    fn a_rejected_write_stays_dirty_and_an_old_acknowledgement_cannot_clear_a_new_edit() {
        let mut saves = Saves {
            revision: 1,
            ..Saves::default()
        };
        assert!(saves.schedule());
        assert!(!saves.schedule());
        // A refused enqueue finishes without an acknowledgement.
        saves.scheduled = false;
        assert!(saves.schedule());
        saves.revision += 1;
        saves.acknowledge(1);
        assert!(saves.dirty());
        saves.acknowledge(2);
        saves.acknowledge(1);
        assert!(!saves.dirty());
    }

    #[test]
    fn a_failed_stage_leaves_the_previous_restored_message_for_an_unrelated_save() {
        let mut previous = logic::PendingSend {
            preparing: vec![],
            intent: None,
            id: "original".into(),
            text: "A".into(),
            contexts: serde_json::json!([]),
            files: vec!["file".into()],
            destinations: Vec::new(),
            restored: true,
        };
        previous.plan(None, "chat", vec![]);
        let mut next = logic::PendingSend {
            id: "next".into(),
            text: "edited".into(),
            restored: false,
            ..previous.clone()
        };
        next.plan(Some(&previous), "chat", vec![]);
        let mut saved = logic::Kept::new();
        saved.entry("chat".to_owned()).or_default().pending = Some(previous.clone());
        let attempt = proposed(&saved, Some(("chat", &next)));
        assert_eq!(attempt["chat"].pending.as_ref(), Some(&next));
        // Drop the proposed write as if the client refused it, then another composer saves.
        drop(attempt);
        saved.entry("other".to_owned()).or_default();
        assert_eq!(
            proposed(&saved, None)["chat"].pending.as_ref(),
            Some(&previous)
        );
    }

    #[test]
    fn an_address_for_a_picture_keeps_every_character_of_its_path() {
        assert_eq!(
            address(Path::new("C:\\Users\\Zoë\\a b#1.png")),
            "file:///C:/Users/Zo%C3%AB/a%20b%231.png"
        );
    }
}
