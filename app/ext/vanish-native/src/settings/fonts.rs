//! The fonts of this computer.

use std::collections::BTreeMap;

use nsh_core::prelude::*;
use tokio::sync::oneshot;

/// A font that text can be set in.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct InstalledFont {
    /// Its name, as a style names it.
    pub family: String,
    /// All its letters are of one width.
    pub monospace: bool,
}

fn families() -> Vec<InstalledFont> {
    let mut fonts = fontdb::Database::new();
    fonts.load_system_fonts();
    let mut families: BTreeMap<String, InstalledFont> = BTreeMap::new();
    for face in fonts.faces() {
        // The first name is the English one. Names with an @ are for vertical text.
        let Some((family, _)) = face.families.first() else {
            continue;
        };
        if family.starts_with(['@', '.']) {
            continue;
        }
        let entry = families.entry(family.to_lowercase()).or_default();
        entry.family.clone_from(family);
        entry.monospace |= face.monospaced;
    }
    families.into_values().collect()
}

/// The fonts of this computer.
#[module]
pub struct Fonts;

#[module]
impl Fonts {
    /// Every installed font by name. Reads the disk, so ask once.
    pub async fn installed() -> Result<Vec<InstalledFont>, String> {
        let (done, read) = oneshot::channel();
        std::thread::Builder::new()
            .name("fonts".to_owned())
            .spawn(move || {
                // Nobody may wait any more.
                let _ = done.send(families());
            })
            .map_err(|error| error.to_string())?;
        read.await
            .map_err(|_| "The installed fonts could not be read.".to_owned())
    }
}
