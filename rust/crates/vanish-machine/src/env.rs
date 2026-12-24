//! The environment of the server as programs are looked up and started with it.

use std::path::{Path, PathBuf};

use vanish_terminal::process::find_program;
use vanish_terminal::types::Env;

#[derive(Debug, Clone, Default)]
pub(crate) struct HostEnv(pub(crate) Env);

impl HostEnv {
    pub(crate) fn current() -> Self {
        Self(
            std::env::vars_os()
                .filter_map(|(key, value)| {
                    Some((key.into_string().ok()?, value.into_string().ok()?))
                })
                .collect(),
        )
    }

    /// A variable that is set and not blank. Windows ignores the case of the name.
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        let value = self.0.get(name).or_else(|| {
            let same = |key: &&String| cfg!(windows) && key.eq_ignore_ascii_case(name);
            self.0.iter().find(|(key, _)| same(key)).map(|(_, v)| v)
        })?;
        (!value.trim().is_empty()).then_some(value)
    }

    pub(crate) fn home(&self) -> Option<PathBuf> {
        let home = self.get("HOME").or_else(|| self.get("USERPROFILE"));
        home.map(PathBuf::from).or_else(std::env::home_dir)
    }

    /// `~` and `~/…` as the home folder; everything else as it is.
    pub(crate) fn expand_home(&self, path: &str) -> String {
        let Some(rest) = path.strip_prefix('~') else {
            return path.to_owned();
        };
        let separated = rest.starts_with('/') || cfg!(windows) && rest.starts_with('\\');
        match self.home() {
            Some(home) if rest.is_empty() => home.to_string_lossy().into_owned(),
            Some(home) if separated => home.join(&rest[1..]).to_string_lossy().into_owned(),
            _ => path.to_owned(),
        }
    }

    pub(crate) fn find(&self, program: &str) -> Option<PathBuf> {
        find_program(
            program,
            &self.0,
            Path::new(if cfg!(windows) { "C:\\" } else { "/" }),
        )
    }

    /// `program` in every PATH folder that has it.
    pub(crate) fn find_all(&self, program: &str) -> Vec<PathBuf> {
        let separator = if cfg!(windows) { ';' } else { ':' };
        let mut found: Vec<PathBuf> = Vec::new();
        for folder in self.get("PATH").unwrap_or_default().split(separator) {
            let mut one = Self::default();
            one.0.insert("PATH".to_owned(), folder.to_owned());
            if let Some(extensions) = self.get("PATHEXT") {
                one.0.insert("PATHEXT".to_owned(), extensions.to_owned());
            }
            if let Some(path) = one.find(program)
                && !found.contains(&path)
            {
                found.push(path);
            }
        }
        found
    }

    pub(crate) fn has_display(&self) -> bool {
        self.get("DISPLAY").is_some() || self.get("WAYLAND_DISPLAY").is_some()
    }

    pub(crate) fn is_wsl(&self) -> bool {
        cfg!(target_os = "linux")
            && (self.0.contains_key("WSL_DISTRO_NAME") || self.0.contains_key("WSL_INTEROP"))
    }

    /// Whether the Windows desktop around this WSL system is where windows should open.
    #[cfg(unix)]
    pub(crate) fn opens_on_windows(&self) -> bool {
        let remote = ["SSH_CONNECTION", "SSH_TTY", "container"];
        self.is_wsl() && !remote.iter().any(|name| self.0.contains_key(*name))
    }
}
