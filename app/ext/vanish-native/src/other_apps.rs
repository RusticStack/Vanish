//! What the other apps of a phone do for this one: take a photo, keep a file, receive one. A PC
//! has file dialogs for that, which are NSH's.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use nsh_core::prelude::*;

#[cfg(target_os = "android")]
use crate::android::{launcher, other_apps as device};

#[cfg(not(target_os = "android"))]
mod device {
    use std::path::PathBuf;

    use nsh_core::picker::PickedFile;

    const NONE: &str = "Only a phone does this.";

    pub async fn take_photo() -> Result<Option<PickedFile>, String> {
        Err(NONE.to_owned())
    }

    pub async fn save(_: PathBuf) -> Result<bool, String> {
        Err(NONE.to_owned())
    }

    pub async fn share(_: PathBuf) -> Result<(), String> {
        Err(NONE.to_owned())
    }
}

#[cfg(not(target_os = "android"))]
mod launcher {
    pub const fn offer(_: &[(String, String)]) {}
}

/// Another app may still read a copy long after the sheet closed.
const KEPT: Duration = Duration::from_secs(24 * 60 * 60);

fn copies() -> Option<PathBuf> {
    Some(nsh_core::cache_dir()?.join("copies"))
}

/// Without what a path would read as a folder.
fn file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:".contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    match name.trim_matches(['.', ' ']) {
        "" => "file".to_owned(),
        name => name.to_owned(),
    }
}

fn clear(folder: &Path, before: SystemTime) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let made = entry.metadata().and_then(|about| about.modified());
        if made.is_ok_and(|made| made < before) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// A line of the menu that a long press on the app's icon opens.
#[derive(Debug, Clone, PartialEq, Eq, JsObject)]
pub struct LauncherLink {
    /// What it is called there.
    pub title: String,
    /// One of Vanish's own links.
    pub link: String,
}

/// The phone's camera, its share sheet, its question where a file goes, and its launcher.
#[module]
pub struct OtherApps;

#[module]
impl OtherApps {
    /// A new place for a copy called `name`, for `save` or `share` to pass on.
    pub fn place(name: String) -> Result<String, String> {
        let copies = copies().ok_or("The phone gave the app no folder.")?;
        if let Some(before) = SystemTime::now().checked_sub(KEPT) {
            clear(&copies, before);
        }
        let folder = copies.join(vanish_client::new_id().to_string());
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("There is no room for a copy: {error}"))?;
        Ok(folder.join(file_name(&name)).to_string_lossy().into_owned())
    }

    /// Lets the camera app take a photo. Null when the user came back without one.
    pub async fn take_photo() -> Result<Option<nsh_core::picker::PickedImage>, String> {
        let photo = device::take_photo().await?;
        Ok(photo.map(nsh_core::picker::PickedImage::new))
    }

    /// Asks where the copy goes and puts it there. False when nobody chose a place.
    pub async fn save(path: String) -> Result<bool, String> {
        device::save(PathBuf::from(path)).await
    }

    /// Offers the copy to the other apps.
    pub async fn share(path: String) -> Result<(), String> {
        device::share(PathBuf::from(path)).await
    }

    /// Puts these into the menu of the app's icon, instead of what was there.
    pub fn offer(links: Vec<LauncherLink>) {
        let links: Vec<_> = links.into_iter().map(|at| (at.title, at.link)).collect();
        launcher::offer(&links);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_never_leaves_its_folder() {
        assert_eq!(file_name("notes.md"), "notes.md");
        assert_eq!(file_name("../../etc/passwd"), "-..-etc-passwd");
        assert_eq!(file_name("a\\b:c.txt"), "a-b-c.txt");
        assert_eq!(file_name(".."), "file");
        assert_eq!(file_name(""), "file");
    }
}
