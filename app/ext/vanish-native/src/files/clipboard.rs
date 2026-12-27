//! A file itself on the clipboard, as a file manager copies it: it can be pasted into a folder, a
//! mail or a chat. NSH reads files from the clipboard and puts none there.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use arboard::{Clipboard, Error};

/// On Linux a program answers for what it copied for as long as it runs, so this one is kept.
static CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);

pub fn copy(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err("There is no file at this path any more.".to_owned());
    }
    let mut kept = CLIPBOARD.lock().unwrap_or_else(PoisonError::into_inner);
    put(&mut kept, path).map_err(|error| match error {
        Error::ClipboardOccupied => "Another program uses the clipboard. Try again.".to_owned(),
        error => error.to_string(),
    })
}

fn put(kept: &mut Option<Clipboard>, path: &Path) -> Result<(), Error> {
    let clipboard = match kept {
        Some(clipboard) => clipboard,
        none => none.insert(Clipboard::new()?),
    };
    // On Windows a text that was copied before would stay beside the file, and a chat would take it.
    clipboard.clear()?;
    clipboard.set().file_list(&[path])
}
