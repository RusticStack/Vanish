//! The browser profiles that the clients' settings name, for agents and schedules that open one.

use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use vanish_contracts::{
    BrowserProfile, BrowserProfileKind, PreviewAutomationProfile, PreviewReportProfilesInput,
};

use crate::browsers::INCOGNITO;
use crate::error::OperationError;

pub(crate) const DEFAULT: &str = "default";
const FRAME_RATE: u64 = 30;

#[derive(Debug, Clone, PartialEq)]
struct Catalog {
    profiles: Vec<BrowserProfile>,
    default: String,
}

/// What the file holds: only what the user made.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    profiles: Vec<BrowserProfile>,
    default_profile_id: String,
}

#[derive(Default)]
struct State {
    /// One per connected client, the latest last.
    reports: Vec<(u64, PreviewReportProfilesInput)>,
    clients: u64,
    catalog: Option<Catalog>,
    /// Only reports change what is saved: clients that leave one by one must not shrink it.
    to_save: Option<Catalog>,
    frame_rate: Option<u64>,
}

pub(crate) struct Profiles {
    path: PathBuf,
    state: Mutex<State>,
    /// What the file holds.
    saved: tokio::sync::Mutex<String>,
}

fn built_in() -> Vec<BrowserProfile> {
    vec![
        BrowserProfile {
            id: DEFAULT.to_owned(),
            name: "Default".to_owned(),
            kind: BrowserProfileKind::Persistent,
        },
        BrowserProfile {
            id: INCOGNITO.to_owned(),
            name: "Incognito".to_owned(),
            kind: BrowserProfileKind::Incognito,
        },
    ]
}

fn resolved<'a>(own: impl IntoIterator<Item = &'a BrowserProfile>, default: &str) -> Catalog {
    let mut profiles = built_in();
    for profile in own {
        if profiles.iter().any(|known| known.id == profile.id) {
            continue;
        }
        profiles.push(BrowserProfile {
            // Only the built-in one leaves nothing behind.
            kind: BrowserProfileKind::Persistent,
            ..profile.clone()
        });
    }
    let default = if profiles.iter().any(|profile| profile.id == default) {
        default
    } else {
        DEFAULT
    };
    Catalog {
        default: default.to_owned(),
        profiles,
    }
}

impl State {
    fn rebuild(&mut self) {
        // The last catalog stays when every client has gone.
        let Some((_, latest)) = self.reports.last() else {
            return;
        };
        let mut all: Vec<&BrowserProfile> = Vec::new();
        for profile in self.reports.iter().flat_map(|(_, report)| &report.profiles) {
            match all.iter_mut().find(|known| known.id == profile.id) {
                Some(known) => *known = profile,
                None => all.push(profile),
            }
        }
        let catalog = resolved(all, &latest.default_profile_id);
        self.catalog = Some(catalog);
    }
}

impl Profiles {
    /// Reads the catalog of the last run.
    pub(crate) fn read(path: PathBuf) -> Self {
        let saved = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            if error.kind() != io::ErrorKind::NotFound {
                tracing::warn!(%error, "the saved browser profiles cannot be read");
            }
            String::new()
        });
        let catalog = if saved.is_empty() {
            None
        } else {
            serde_json::from_str::<Saved>(&saved)
                .inspect_err(
                    |error| tracing::warn!(%error, "the saved browser profiles are unreadable"),
                )
                .ok()
                .map(|saved| resolved(&saved.profiles, &saved.default_profile_id))
        };
        Self {
            path,
            state: Mutex::new(State {
                to_save: catalog.clone(),
                catalog,
                ..State::default()
            }),
            saved: tokio::sync::Mutex::new(saved),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn client(&self) -> u64 {
        let mut state = self.state();
        state.clients += 1;
        state.clients
    }

    pub(crate) fn leave(&self, client: u64) {
        let mut state = self.state();
        state.reports.retain(|(known, _)| *known != client);
        state.rebuild();
    }

    pub(crate) async fn report(&self, client: u64, report: PreviewReportProfilesInput) {
        {
            let mut state = self.state();
            if report.recording_frame_rate.is_some() {
                state.frame_rate = report.recording_frame_rate;
            }
            state.reports.retain(|(known, _)| *known != client);
            state.reports.push((client, report));
            state.rebuild();
            state.to_save = state.catalog.clone();
        }
        let mut saved = self.saved.lock().await;
        let Some(catalog) = self.state().to_save.clone() else {
            return;
        };
        let own = Saved {
            profiles: catalog
                .profiles
                .into_iter()
                .filter(|profile| profile.id != DEFAULT && profile.id != INCOGNITO)
                .collect(),
            default_profile_id: catalog.default,
        };
        let Ok(contents) = serde_json::to_string(&own) else {
            return;
        };
        if *saved == contents {
            return;
        }
        match self.write(&contents).await {
            Ok(()) => *saved = contents,
            Err(error) => tracing::warn!(%error, "the browser profiles could not be saved"),
        }
    }

    async fn write(&self, contents: &str) -> io::Result<()> {
        if let Some(folder) = self.path.parent() {
            tokio::fs::create_dir_all(folder).await?;
        }
        let staged = self
            .path
            .with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let written = async {
            tokio::fs::write(&staged, contents).await?;
            tokio::fs::rename(&staged, &self.path).await
        }
        .await;
        if written.is_err() {
            // It may never have been made.
            let _ = tokio::fs::remove_file(&staged).await;
        }
        written
    }

    /// The pictures a second of a recording, as the last client wanted them.
    pub(crate) fn frame_rate(&self) -> u64 {
        self.state().frame_rate.unwrap_or(FRAME_RATE)
    }

    /// What agents may choose from, and the default when a client named one.
    pub(crate) fn status(&self) -> (Vec<PreviewAutomationProfile>, Option<String>) {
        let (profiles, default) = match self.state().catalog.clone() {
            Some(catalog) => (catalog.profiles, Some(catalog.default)),
            None => (built_in(), None),
        };
        let shown = profiles
            .into_iter()
            .map(|profile| PreviewAutomationProfile {
                incognito: (profile.kind == BrowserProfileKind::Incognito).then_some(true),
                id: profile.id,
                name: profile.name,
            })
            .collect();
        (shown, default)
    }

    /// The profile an agent asks for by its id or name; the default one when it names none.
    pub(crate) fn choose(&self, wanted: Option<&str>) -> Result<Option<String>, OperationError> {
        let catalog = self.state().catalog.clone();
        let Some(wanted) = wanted else {
            return Ok(catalog.map(|catalog| catalog.default));
        };
        let profiles = catalog.map_or_else(built_in, |catalog| catalog.profiles);
        let name = wanted.to_lowercase();
        let found = profiles
            .iter()
            .find(|profile| profile.id == wanted)
            .or_else(|| {
                profiles
                    .iter()
                    .find(|profile| profile.name.to_lowercase() == name)
            });
        if let Some(profile) = found {
            return Ok(Some(profile.id.clone()));
        }
        let names: Vec<String> = profiles
            .iter()
            .map(|profile| format!("{} (id {})", profile.name, profile.id))
            .collect();
        Err(OperationError::UnknownProfile(format!(
            "No browser profile is named \"{wanted}\". Use one of: {}.",
            names.join(", ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(profiles: &[(&str, &str)], default: &str) -> PreviewReportProfilesInput {
        PreviewReportProfilesInput {
            profiles: profiles
                .iter()
                .map(|(id, name)| BrowserProfile {
                    id: (*id).to_owned(),
                    name: (*name).to_owned(),
                    kind: BrowserProfileKind::Persistent,
                })
                .collect(),
            default_profile_id: default.to_owned(),
            recording_frame_rate: None,
        }
    }

    #[tokio::test]
    async fn the_last_report_survives_its_client_and_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state").join("profiles.json");
        let profiles = Profiles::read(path.clone());
        assert_eq!(profiles.choose(None), Ok(None));
        let (first, second) = (profiles.client(), profiles.client());
        profiles.report(first, report(&[("w", "Work")], "w")).await;
        profiles
            .report(second, report(&[("w", "Office"), ("h", "Home")], "gone"))
            .await;
        assert_eq!(profiles.choose(None), Ok(Some("default".to_owned())));
        assert_eq!(profiles.choose(Some("office")), Ok(Some("w".to_owned())));
        profiles.leave(second);
        assert_eq!(profiles.choose(None), Ok(Some("w".to_owned())));
        profiles.leave(first);
        assert_eq!(profiles.choose(Some("Work")), Ok(Some("w".to_owned())));

        let again = Profiles::read(path);
        assert_eq!(again.choose(Some("HOME")), Ok(Some("h".to_owned())));
        assert_eq!(
            again.choose(Some("Work")).unwrap_err().to_string(),
            "No browser profile is named \"Work\". Use one of: Default (id default), Incognito (id incognito), Office (id w), Home (id h)."
        );
        let (shown, default) = again.status();
        assert_eq!(default.as_deref(), Some("default"));
        assert_eq!(
            shown
                .iter()
                .filter(|profile| profile.incognito == Some(true))
                .count(),
            1
        );
    }
}
