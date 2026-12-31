//! The ids that new chats will get. Terminals, browser tabs and secrets already belong to them.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;

use super::files::{blocking, write_file};
use super::wire::{Reply, run};
use crate::{Client, CommandError, Id, ServerKey};

type Projects = BTreeMap<String, BTreeMap<String, Id>>;

/// Only a changed snapshot needs a write. The UI can keep using the last acknowledged
/// map while a handover is on its way to disk.
#[derive(Debug, Clone, Default)]
pub struct NextChats {
    file: Option<PathBuf>,
    ids: Arc<Projects>,
    revision: u64,
    saved: u64,
}

impl NextChats {
    /// The first screen needs the ids of its existing tabs.
    #[must_use]
    pub fn open(file: Option<PathBuf>) -> Self {
        let read = file.as_deref().map(std::fs::read);
        let ids = match read {
            Some(Ok(bytes)) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                eprintln!("vanish-client: the ids of new chats are made anew: {error}");
                BTreeMap::new()
            }),
            Some(Err(error)) if error.kind() != ErrorKind::NotFound => {
                eprintln!("vanish-client: the ids of new chats are made anew: {error}");
                BTreeMap::new()
            }
            _ => BTreeMap::new(),
        };
        Self {
            file,
            ids: Arc::new(ids),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn dirty(&self) -> bool {
        self.file.is_some() && self.saved != self.revision
    }

    /// Looking up what may be open beside a draft must not create one.
    #[must_use]
    pub fn known(&self, server: &ServerKey, project: Option<&Id>) -> Option<Id> {
        self.ids
            .get(&*server.0)?
            .get(project.map_or("", |id| id))
            .cloned()
    }

    /// An existing chat may have claimed this id between sending and hearing back.
    pub fn id(
        &mut self,
        server: &ServerKey,
        project: Option<&Id>,
        taken: impl Fn(&Id) -> bool,
    ) -> Id {
        match self.known(server, project) {
            Some(id) if !taken(&id) => id,
            _ => self.renew(server, project),
        }
    }

    /// The chat was sent. The one after it gets an id of its own.
    pub fn renew(&mut self, server: &ServerKey, project: Option<&Id>) -> Id {
        let id = crate::new_id();
        let of_server = Arc::make_mut(&mut self.ids)
            .entry(server.to_string())
            .or_default();
        of_server.insert(project.map_or("", |id| id).to_owned(), id.clone());
        self.revision += 1;
        id
    }

    /// A temporary project never gets a successor. Only an observed real source
    /// starts another chat. The caller has already set aside any occupied target.
    pub fn hand_over(
        &mut self,
        server: &ServerKey,
        from: Option<&Id>,
        to: Option<&Id>,
        observed: bool,
    ) -> (Option<Id>, Option<Id>) {
        let from_key = from.map_or("", |id| &**id);
        let to_key = to.map_or("", |id| &**id);
        let Some(moved) = self.known(server, from) else {
            return (None, self.known(server, to));
        };
        if from_key == to_key {
            return (Some(moved.clone()), Some(moved));
        }
        let Some(ids) = Arc::make_mut(&mut self.ids).get_mut(&*server.0) else {
            return (None, None);
        };
        ids.remove(from_key);
        ids.insert(to_key.to_owned(), moved.clone());
        let replacement = (observed && !from_key.contains('#')).then(crate::new_id);
        if let Some(id) = &replacement {
            ids.insert(from_key.to_owned(), id.clone());
        }
        self.revision += 1;
        (replacement, Some(moved))
    }

    /// A discarded, set-aside draft is no longer available for Undo.
    pub fn retire(&mut self, server: &ServerKey, project: &str) {
        if project.contains('#')
            && self
                .ids
                .get(&*server.0)
                .is_some_and(|ids| ids.contains_key(project))
            && let Some(ids) = Arc::make_mut(&mut self.ids).get_mut(&*server.0)
            && ids.remove(project).is_some()
        {
            self.revision += 1;
        }
    }

    fn save(&mut self) -> Result<(), CommandError> {
        if let Some(file) = &self.file
            && self.dirty()
        {
            let failed = || CommandError::Refused {
                tag: None,
                message: "The ids of new chats could not be saved.".into(),
            };
            let bytes = serde_json::to_vec(&*self.ids).map_err(|_| failed())?;
            write_file(file, &bytes).map_err(|_| failed())?;
            self.saved = self.revision;
        }
        Ok(())
    }

    /// Only the writer's acknowledged snapshot may replace the displayed map.
    pub fn write(mut self, client: &Client) -> Reply<Self> {
        run(client, move |_| {
            blocking(move || {
                self.save()?;
                Ok(self)
            })
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn set_aside_round_trips_keep_the_original_owner_and_no_temporary_ids() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("composer").join("new-chats.json");
        let (server, project) = (ServerKey::new("local"), Id::from("p1"));
        let mut chats = NextChats::open(Some(file.clone()));
        let known = chats.id(&server, Some(&project), |_| false);
        chats.save().unwrap();
        let start = chats.revision;
        for _ in 0..1000 {
            let aside = Id::from(format!("p1#{}", crate::new_id()));
            let (fresh, moved) = chats.hand_over(&server, Some(&project), Some(&aside), true);
            assert_ne!(fresh.as_ref(), Some(&known));
            assert_eq!(moved.as_ref(), Some(&known));
            let (retired, back) = chats.hand_over(&server, Some(&aside), Some(&project), true);
            assert_eq!(retired, None);
            assert_eq!(back.as_ref(), Some(&known));
            assert_eq!(chats.ids["local"].len(), 1);
        }
        assert_eq!(chats.revision - start, 2000);
        chats.save().unwrap();
        let restart = NextChats::open(Some(file));
        assert_eq!(restart.known(&server, Some(&project)), Some(known));
        assert_eq!(restart.ids["local"].len(), 1);
    }

    #[test]
    fn a_failed_handover_keeps_the_acknowledged_tabs_and_terminals() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("new-chats.json");
        let server = ServerKey::new("local");
        let (first, second, aside) = (Id::from("one"), Id::from("two"), Id::from("two#aside"));
        let mut current = NextChats::open(Some(file.clone()));
        let tabs = current.id(&server, Some(&first), |_| false);
        let terminal = current.id(&server, Some(&second), |_| false);
        current.save().unwrap();
        let mut proposed = current.clone();
        proposed.hand_over(&server, Some(&second), Some(&aside), true);
        proposed.hand_over(&server, Some(&first), Some(&second), false);
        let blocked = file.with_extension("partial");
        std::fs::create_dir(&blocked).unwrap();
        assert!(proposed.save().is_err());
        assert!(proposed.dirty());
        assert_eq!(NextChats::open(Some(file.clone())).ids, current.ids);
        std::fs::remove_dir(blocked).unwrap();
        proposed.save().unwrap();
        let mut after = NextChats::open(Some(file));
        assert_eq!(after.known(&server, Some(&second)), Some(tabs));
        assert_eq!(after.known(&server, Some(&aside)), Some(terminal));
        assert_eq!(after.known(&server, Some(&first)), None);
        after.retire(&server, &aside);
        assert!(after.known(&server, Some(&aside)).is_none());
    }

    #[test]
    fn an_unobserved_move_never_allocates_a_missing_id() {
        let server = ServerKey::new("local");
        let mut chats = NextChats::default();
        let aside = Id::from("project#aside");
        assert_eq!(
            chats.hand_over(&server, Some(&aside), None, true),
            (None, None)
        );
        assert_eq!(chats.revision(), 0);
        assert!(chats.ids.is_empty());
        let original = chats.id(&server, None, |_| false);
        let (source, moved) = chats.hand_over(&server, None, Some(&aside), false);
        assert_eq!(source, None);
        assert_eq!(moved, Some(original));
        assert_eq!(chats.ids["local"].len(), 1);
        assert_eq!(chats.known(&server, None), None);
    }

    #[test]
    fn an_unsent_chat_keeps_its_id_until_it_is_sent() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("composer").join("new-chats.json");
        let (server, project) = (ServerKey::new("local"), Id::from("p1"));
        let free = |_: &Id| false;

        let mut chats = NextChats::open(Some(file.clone()));
        let first = chats.id(&server, Some(&project), free);
        assert_eq!(chats.id(&server, Some(&project), free), first);
        assert_ne!(chats.id(&server, None, free), first);
        assert_ne!(
            chats.id(&ServerKey::new("other"), Some(&project), free),
            first
        );

        chats.save().unwrap();
        let mut later = NextChats::open(Some(file.clone()));
        assert_eq!(later.id(&server, Some(&project), free), first);
        later.renew(&server, Some(&project));
        let second = later.id(&server, Some(&project), free);
        assert_ne!(second, first);

        // Sent, but the app ended before it heard so.
        later.save().unwrap();
        let mut again = NextChats::open(Some(file.clone()));
        let third = again.id(&server, Some(&project), |id| *id == second);
        assert_ne!(third, second);
        assert_eq!(again.id(&server, Some(&project), free), third);

        let aside = Id::from("p1#a");
        again.hand_over(&server, Some(&project), Some(&aside), true);
        assert_ne!(again.id(&server, Some(&project), free), third);
        again.hand_over(&server, Some(&aside), Some(&project), false);
        assert_eq!(again.id(&server, Some(&project), free), third);

        std::fs::write(&file, "not json").unwrap();
        assert_ne!(
            NextChats::open(Some(file)).id(&server, Some(&project), free),
            third
        );
    }
}
