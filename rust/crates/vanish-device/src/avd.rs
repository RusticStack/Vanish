//! The virtual devices the user made in Android Studio, read from their files. Asking the emulator
//! for them takes a second and tells only their names.

use std::path::{Path, PathBuf};

use crate::sdk::{self, Variables};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Avd {
    /// What the emulator calls it.
    pub(crate) id: String,
    /// What Android Studio shows.
    pub(crate) name: String,
    pub(crate) version: Option<String>,
}

/// Where the emulator looks, in its order.
pub(crate) fn folder(variables: Variables) -> Option<PathBuf> {
    sdk::folder(variables, "ANDROID_AVD_HOME")
        .or_else(|| Some(sdk::folder(variables, "ANDROID_USER_HOME")?.join("avd")))
        .or_else(|| Some(sdk::home(variables)?.join(".android").join("avd")))
}

pub(crate) fn list(folder: &Path) -> Vec<Avd> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<Avd> = entries
        .flatten()
        .filter_map(|entry| read(folder, &entry.path()))
        .collect();
    found.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    found
}

fn read(folder: &Path, file: &Path) -> Option<Avd> {
    if file.extension()? != "ini" {
        return None;
    }
    let id = file.file_stem()?.to_str()?.to_owned();
    let entry = Ini::read(file)?;
    let content = [
        entry.get("path").map(PathBuf::from),
        entry
            .get("path.rel")
            .and_then(|path| Some(folder.parent()?.join(path))),
    ]
    .into_iter()
    .flatten()
    .find(|path| path.is_dir())?;
    let config = Ini::read(&content.join("config.ini"))?;
    let level = entry
        .get("target")
        .and_then(|target| target.strip_prefix("android-"))
        .or_else(|| {
            config
                .get("image.sysdir.1")?
                .split(['/', '\\'])
                .find_map(|part| part.strip_prefix("android-"))
        });
    Some(Avd {
        name: config
            .get("avd.ini.displayname")
            .map_or_else(|| id.replace('_', " "), str::to_owned),
        version: level.map(version),
        id,
    })
}

/// "android-35" as people call it.
fn version(level: &str) -> String {
    let name = match level.split('.').next().unwrap_or(level) {
        "24" => "7.0",
        "25" => "7.1",
        "26" => "8.0",
        "27" => "8.1",
        "28" => "9",
        "29" => "10",
        "30" => "11",
        "31" => "12",
        "32" => "12L",
        "33" => "13",
        "34" => "14",
        "35" => "15",
        "36" => "16",
        "37" => "17",
        _ => return format!("Android API {level}"),
    };
    format!("Android {name}")
}

/// Lines of "key=value". The emulator writes them again with spaces around the sign.
pub(crate) struct Ini(Vec<(String, String)>);

impl Ini {
    pub(crate) fn read(file: &Path) -> Option<Self> {
        let text = std::fs::read(file).ok()?;
        let lines = String::from_utf8_lossy(&text)
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
            .collect();
        Some(Self(lines))
    }

    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(name, value)| name == key && !value.is_empty())
            .map(|(_, value)| value.as_str())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn reads_names_and_versions_of_every_device() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("avd");
        let make = |id: &str, entry: &str, config: Option<&str>| {
            let content = folder.join(format!("{id}.avd"));
            std::fs::create_dir_all(&content).unwrap();
            std::fs::write(folder.join(format!("{id}.ini")), entry).unwrap();
            if let Some(config) = config {
                std::fs::write(content.join("config.ini"), config).unwrap();
            }
        };
        make(
            "Pixel_9",
            &format!(
                "path={}\r\ntarget=android-36",
                folder.join("Pixel_9.avd").display()
            ),
            Some("avd.ini.displayname = Pixel 9\nhw.ramSize = 2048"),
        );
        make(
            "Medium_Phone",
            "path=/moved/away\npath.rel=avd/Medium_Phone.avd",
            Some("image.sysdir.1=system-images\\android-35\\google_apis\\x86_64\\"),
        );
        make("broken", "path.rel=avd/broken.avd\ntarget=android-30", None);
        let device = |id: &str, name: &str, version: &str| Avd {
            id: id.to_owned(),
            name: name.to_owned(),
            version: Some(version.to_owned()),
        };
        assert_eq!(
            list(&folder),
            [
                device("Medium_Phone", "Medium Phone", "Android 15"),
                device("Pixel_9", "Pixel 9", "Android 16"),
            ]
        );
        assert_eq!(list(&home.path().join("nowhere")), []);
        assert_eq!(version("38"), "Android API 38");
    }
}
