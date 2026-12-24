//! Finds the Android SDK the user has. Nothing is ever installed.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use vanish_contracts::DeviceTools;

const ADB: &str = if cfg!(windows) { "adb.exe" } else { "adb" };
const EMULATOR: &str = if cfg!(windows) {
    "emulator.exe"
} else {
    "emulator"
};

/// What this module reads of the computer, so that tests can invent it.
pub(crate) type Variables<'a> = &'a (dyn Fn(&str) -> Option<OsString> + Send + Sync);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Sdk {
    pub(crate) root: Option<PathBuf>,
    pub(crate) adb: Option<PathBuf>,
    pub(crate) emulator: Option<PathBuf>,
}

impl Sdk {
    pub(crate) fn tools(&self) -> DeviceTools {
        DeviceTools {
            sdk: self.root.as_ref().map(|root| root.display().to_string()),
            adb: self.adb.is_some(),
            emulator: self.emulator.is_some(),
        }
    }

    fn at(root: PathBuf) -> Self {
        let file = |folder: &str, name: &str| {
            let path = root.join(folder).join(name);
            path.is_file().then_some(path)
        };
        Self {
            adb: file("platform-tools", ADB),
            emulator: file("emulator", EMULATOR),
            root: Some(root),
        }
    }

    /// The complete SDK that is named first, or else the best of what there is.
    pub(crate) fn find(variables: Variables) -> Self {
        let configured: Vec<PathBuf> = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
            .iter()
            .filter_map(|name| folder(variables, name))
            .collect();
        let home = home(variables);
        let usual = [
            home.as_ref().map(|home| home.join("Library/Android/sdk")),
            home.as_ref().map(|home| home.join("Android/Sdk")),
            folder(variables, "LOCALAPPDATA").map(|data| data.join("Android").join("Sdk")),
        ];
        let named = configured.first().cloned();
        let mut found: Vec<Self> = configured
            .into_iter()
            .chain(usual.into_iter().flatten())
            .map(Self::at)
            .collect();
        found.extend(on_path(variables));
        // The first of the best: `max_by_key` would take the last.
        let best = found.iter().map(Self::worth).max().unwrap_or(0);
        if best > 0
            && let Some(sdk) = found.into_iter().find(|sdk| sdk.worth() == best)
        {
            return sdk;
        }
        Self {
            root: named,
            ..Self::default()
        }
    }

    fn worth(&self) -> u8 {
        u8::from(self.adb.is_some()) * 2 + u8::from(self.emulator.is_some())
    }
}

/// Distributions put a link to adb on PATH; the SDK is where it leads.
fn on_path(variables: Variables) -> Option<Sdk> {
    let path = variables("PATH")?;
    let adb = std::env::split_paths(&path)
        .map(|folder| folder.join(ADB))
        .find(|file| file.is_file())?;
    let real = std::fs::canonicalize(&adb).unwrap_or_else(|_| adb.clone());
    let root = real
        .parent()
        .filter(|folder| folder.ends_with("platform-tools"))
        .and_then(Path::parent);
    let mut sdk = root.map_or_else(Sdk::default, |root| Sdk::at(root.to_path_buf()));
    sdk.adb.get_or_insert(adb);
    Some(sdk)
}

pub(crate) fn folder(variables: Variables, name: &str) -> Option<PathBuf> {
    variables(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn home(variables: Variables) -> Option<PathBuf> {
    folder(
        variables,
        if cfg!(windows) { "USERPROFILE" } else { "HOME" },
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn install(root: &Path, folder: &str, name: &str) {
        std::fs::create_dir_all(root.join(folder)).unwrap();
        std::fs::write(root.join(folder).join(name), "").unwrap();
    }

    fn find(variables: &[(&str, &Path)]) -> Sdk {
        let variables: HashMap<String, OsString> = variables
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.as_os_str().to_owned()))
            .collect();
        Sdk::find(&move |name| variables.get(name).cloned())
    }

    #[test]
    fn a_complete_sdk_goes_before_one_that_is_named_first() {
        let folder = tempfile::tempdir().unwrap();
        let (partial, complete) = (
            folder.path().join("partial"),
            folder.path().join("complete"),
        );
        install(&partial, "platform-tools", ADB);
        install(&complete, "platform-tools", ADB);
        install(&complete, "emulator", EMULATOR);
        let sdk = find(&[("ANDROID_HOME", &partial), ("ANDROID_SDK_ROOT", &complete)]);
        assert_eq!(sdk.root.as_deref(), Some(complete.as_path()));
        let sdk = find(&[("ANDROID_HOME", &partial)]);
        assert_eq!(sdk.root.as_deref(), Some(partial.as_path()));
        assert!(sdk.adb.is_some() && sdk.emulator.is_none());
    }

    #[test]
    fn a_configured_folder_without_tools_is_named() {
        let folder = tempfile::tempdir().unwrap();
        let sdk = find(&[("ANDROID_HOME", folder.path())]);
        assert_eq!(sdk.root.as_deref(), Some(folder.path()));
        assert!(sdk.adb.is_none());
        assert_eq!(find(&[]), Sdk::default());
    }

    #[test]
    fn the_program_on_the_path_leads_to_its_sdk() {
        let folder = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(folder.path()).unwrap().join("sdk");
        install(&root, "platform-tools", ADB);
        install(&root, "emulator", EMULATOR);
        let sdk = find(&[("PATH", &root.join("platform-tools"))]);
        assert_eq!(sdk.root.as_deref(), Some(root.as_path()));
        assert!(sdk.emulator.is_some());
        let alone = folder.path().join("bin");
        install(folder.path(), "bin", ADB);
        let sdk = find(&[("PATH", &alone)]);
        assert_eq!((sdk.root, sdk.adb), (None, Some(alone.join(ADB))));
    }
}
