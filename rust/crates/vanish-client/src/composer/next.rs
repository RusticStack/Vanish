//! The ids that new chats will get. What stands beside an unsent chat, its terminals, browser tabs
//! and secrets, belongs to that id from the start, so the chat has it all once it is sent.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::PathBuf;

use super::files::write_file;
use crate::{Id, ServerKey};

/// The next id of each project, the same one after the app started again: a shell that runs in an
/// unsent chat must not be lost.
#[derive(Debug, Default)]
pub struct NextChats {
    /// Without a file they last as long as the app runs.
    file: Option<PathBuf>,
    /// By server, then by project; a chat without a project is under "".
    ids: BTreeMap<String, BTreeMap<String, Id>>,
}

impl NextChats {
    /// Reads what an earlier run kept. The file is tiny, and the first screen needs its ids.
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
        Self { file, ids }
    }

    /// The id that the next new chat of a project gets. `taken` says that a chat has it already:
    /// the app ended between sending it and hearing so.
    pub fn id(
        &mut self,
        server: &ServerKey,
        project: Option<&Id>,
        taken: impl Fn(&Id) -> bool,
    ) -> Id {
        let of_server = self.ids.get(&*server.0);
        match of_server.and_then(|ids| ids.get(project.map_or("", |id| id))) {
            Some(id) if !taken(id) => id.clone(),
            _ => self.renew(server, project),
        }
    }

    /// The chat was sent: the one after it gets an id of its own.
    pub fn renew(&mut self, server: &ServerKey, project: Option<&Id>) -> Id {
        let id = crate::new_id();
        let of_server = self.ids.entry(server.to_string()).or_default();
        of_server.insert(project.map_or("", |id| id).to_owned(), id.clone());
        self.save();
        id
    }

    /// An unsent chat goes to another project, or is put aside under a name of its own, and its id
    /// goes along. Its old place gets a new id when somebody asks.
    pub fn hand_over(&mut self, server: &ServerKey, from: Option<&Id>, to: Option<&Id>) {
        let name = |project: Option<&Id>| project.map_or("", |id| id).to_owned();
        let of_server = self.ids.entry(server.to_string()).or_default();
        if let Some(id) = of_server.remove(&name(from)) {
            of_server.insert(name(to), id);
            self.save();
        }
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let written = serde_json::to_vec(&self.ids)
            .map_err(std::io::Error::from)
            .and_then(|bytes| write_file(file, &bytes));
        if let Err(error) = written {
            eprintln!("vanish-client: the ids of new chats could not be kept: {error}");
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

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

        let mut later = NextChats::open(Some(file.clone()));
        assert_eq!(later.id(&server, Some(&project), free), first);
        later.renew(&server, Some(&project));
        let second = later.id(&server, Some(&project), free);
        assert_ne!(second, first);

        // Sent, but the app ended before it heard so.
        let mut again = NextChats::open(Some(file.clone()));
        let third = again.id(&server, Some(&project), |id| *id == second);
        assert_ne!(third, second);
        assert_eq!(again.id(&server, Some(&project), free), third);

        let aside = Id::from("p1#a");
        again.hand_over(&server, Some(&project), Some(&aside));
        assert_ne!(again.id(&server, Some(&project), free), third);
        again.hand_over(&server, Some(&aside), Some(&project));
        assert_eq!(again.id(&server, Some(&project), free), third);

        std::fs::write(&file, "not json").unwrap();
        assert_ne!(
            NextChats::open(Some(file)).id(&server, Some(&project), free),
            third
        );
    }
}
