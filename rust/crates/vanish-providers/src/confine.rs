//! Keeps the accounts of a test server inside one folder, away from the programs and the sign-ins
//! of whoever runs it.

use std::path::{Component, Path, PathBuf};

use vanish_contracts::CodexSettingsSetupMode;

use crate::env::{self, Env};
use crate::instances::{Driver, DriverSettings, Instance};
use crate::process;

/// What leads a program to a home folder or a sign-in.
const FOLDERS: [&str; 11] = [
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "CODEX_HOME",
    "CODEX_SQLITE_HOME",
    "CLAUDE_CONFIG_DIR",
    "GEMINI_HOME",
    "GOOGLE_APPLICATION_CREDENTIALS",
];

fn is_inside(path: &Path, folder: &Path) -> bool {
    // The nearest part that exists shows where links lead.
    let real = path
        .ancestors()
        .find_map(|part| std::fs::canonicalize(part).ok());
    !path.components().any(|part| part == Component::ParentDir)
        && real.is_some_and(|real| real.starts_with(folder))
}

/// Why this account must not be used by a server that is kept in `folder`. Nothing of the account
/// may be made or started before this was asked.
pub(crate) fn refusal(instance: &Instance, base: &Env, folder: &Path) -> Option<String> {
    let refused = |what: &str| Some(format!("This test server stays in its own folder: {what}."));
    let Ok(folder) = std::fs::canonicalize(folder) else {
        return refused("it is missing");
    };
    let variables = instance.config.environment.as_deref().unwrap_or_default();
    let env = env::for_instance(base, variables);
    let home = env::home(&env);
    if home.as_os_str().is_empty() || env::home(base) != home {
        return refused("the account has no home folder there");
    }
    for name in FOLDERS {
        let value = env::get(&env, name).filter(|value| !value.trim().is_empty());
        if value.is_some_and(|value| !is_inside(Path::new(value), &folder)) {
            return refused(name);
        }
    }
    let path = env::get(&env, "PATH").unwrap_or_default();
    if !std::env::split_paths(path).all(|entry| is_inside(&entry, &folder)) {
        return refused("PATH");
    }

    let setting = |name: &str| -> Option<PathBuf> {
        let text = instance.config.config.as_ref()?.get(name)?.as_str()?.trim();
        (!text.is_empty()).then(|| env::expand_home(text, &home))
    };
    for name in ["homePath", "shadowHomePath", "geminiDir"] {
        if setting(name).is_some_and(|path| !is_inside(&path, &folder)) {
            return refused(name);
        }
    }
    // A sign-in with ChatGPT talks to OpenAI without any program.
    if matches!(&instance.settings, DriverSettings::Codex(settings)
        if settings.setup_mode == Some(CodexSettingsSetupMode::Managed))
    {
        return refused("setupMode");
    }
    let usual = match instance.driver {
        Driver::Codex => "codex",
        Driver::Claude => "claude",
        Driver::Antigravity => "agy",
        Driver::Replay => return None,
    };
    // One that is missing would be looked up on this process's own PATH.
    let program = setting("binaryPath").unwrap_or_else(|| usual.into());
    let program = process::locate(&program.to_string_lossy(), &env);
    if !program.is_some_and(|program| is_inside(&program, &folder)) {
        return refused("the program");
    }
    None
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{Value, json};
    use vanish_contracts::ProviderInstanceId;

    use super::*;

    #[test]
    fn nothing_outside_the_folder_can_be_used() {
        let root = tempfile::tempdir().unwrap();
        let (folder, owner) = (root.path().join("fakes"), root.path().join("owner"));
        let suffix = if cfg!(windows) { ".cmd" } else { "" };
        for name in ["codex", "claude", "agy"] {
            for place in [&folder, &owner] {
                fs::create_dir_all(place.join("home")).unwrap();
                process::write_empty_program(&place.join(format!("{name}{suffix}")));
            }
        }
        let text = |path: &Path| path.to_str().unwrap().to_owned();
        let env = |home: &Path, path: &Path| -> Env {
            ["HOME", "USERPROFILE"]
                .map(|name| (name.to_owned(), text(home)))
                .into_iter()
                .chain([("PATH".to_owned(), text(path))])
                .collect()
        };
        let inside = env(&folder.join("home"), &folder);
        let refusal = |instance: Value, base: &Env| {
            let config = serde_json::from_value(instance).unwrap();
            let id = ProviderInstanceId::new("one").unwrap();
            super::refusal(&Instance::read(&id, &config).unwrap(), base, &folder)
        };

        for driver in ["codex", "claudeAgent", "antigravity"] {
            let plain = json!({ "driver": driver, "enabled": true });
            assert_eq!(refusal(plain.clone(), &inside), None);
            // The owner's profile, or programs.
            assert!(refusal(plain.clone(), &env(&owner.join("home"), &folder)).is_some());
            assert!(refusal(plain.clone(), &env(&folder.join("home"), &owner)).is_some());
            assert!(refusal(plain.clone(), &Env::new()).is_some());
            for name in ["CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
                let mut base = inside.clone();
                base.insert(name.to_owned(), text(&owner));
                assert!(refusal(plain.clone(), &base).is_some(), "{name}");
                let mut own = plain.clone();
                own["environment"] = json!([{ "name": name, "value": text(&owner) }]);
                assert!(refusal(own, &inside).is_some(), "{name}");
            }
            let program = |path: &Path| json!({ "driver": driver, "enabled": true, "config": { "binaryPath": text(path) } });
            assert_eq!(
                refusal(program(&folder.join(format!("claude{suffix}"))), &inside),
                None
            );
            assert!(refusal(program(&owner.join(format!("claude{suffix}"))), &inside).is_some());
            assert!(
                refusal(
                    program(&folder.join(format!("../owner/claude{suffix}"))),
                    &inside
                )
                .is_some()
            );
            assert!(
                refusal(program(Path::new("node")), &inside).is_some(),
                "found nowhere there"
            );
        }
        for (driver, key) in [
            ("codex", "homePath"),
            ("codex", "shadowHomePath"),
            ("claudeAgent", "homePath"),
            ("antigravity", "geminiDir"),
        ] {
            let kept =
                |path: &str| json!({ "driver": driver, "enabled": true, "config": { key: path } });
            assert_eq!(refusal(kept("~/.other"), &inside), None);
            assert!(refusal(kept(&text(&owner)), &inside).is_some(), "{key}");
            assert!(
                refusal(kept(&text(&folder.join("new/../../owner"))), &inside).is_some(),
                "{key}"
            );
        }
        let managed = json!({ "driver": "codex", "config": { "setupMode": "managed" } });
        assert!(refusal(managed, &inside).is_some());
    }
}
