//! The commands and skills of the folder a composer writes in. The config has only those that an
//! account finds everywhere: a composer asks for its folder when it opens, and again when the
//! server says that it found others.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::json;
use vanish_contracts::{
    DateTimeUtc, ServerProvider, ServerProviderState, ServerProviderWorkspaceSnapshot, methods,
};

use super::models::{Selection, provider, workspace};
use super::wire::{call, run};
use crate::core::Core;
use crate::{Client, CommandError, Id, Phase, ServerConfig, ServerKey, ServerSnapshot};

/// The server reads a folder again only when it did so longer ago than this.
const KEPT_MILLIS: i64 = 5 * 60 * 1000;
/// Folders kept per account.
const MAX_FOLDERS: usize = 16;

/// What was known of an account when one of its folders was asked for. When it differs, the folder
/// may have other skills.
#[derive(Debug, Clone, PartialEq)]
struct Account {
    status: ServerProviderState,
    rescanned_at: Option<String>,
}

/// An account and a folder.
type Place = (Id, Id);

/// A question about a folder, for all composers that show it.
pub(crate) struct Asked {
    account: Account,
    at: DateTimeUtc,
    is_answered: bool,
}

impl Asked {
    /// Whether another question would bring nothing else.
    fn holds(&self, account: &Account, now: DateTimeUtc) -> bool {
        let age = now.epoch_millis() - self.at.epoch_millis();
        self.account == *account && (!self.is_answered || (0..KEPT_MILLIS).contains(&age))
    }
}

pub(crate) type Folders = HashMap<Place, Asked>;

/// The folder that one composer shows, as it was asked for.
#[derive(Debug, Default)]
pub struct ShownFolder(Option<(Place, Account)>);

impl ShownFolder {
    /// Asks the server when this is another folder or account than before, when the account
    /// changed, and when the connection is back.
    pub fn show(
        &mut self,
        client: &Client,
        server: &ServerSnapshot,
        selection: Option<&Selection>,
        folder: Option<&str>,
    ) {
        let shown = selection.zip(folder).and_then(|(selection, folder)| {
            let config = server.config.as_deref()?;
            let account = provider(config, &selection.instance)?;
            let can_answer = account.enabled && server.connection.phase == Phase::Connected;
            can_answer.then(|| {
                let account = Account {
                    status: account.status,
                    rescanned_at: account.workspace_rescanned_at.clone(),
                };
                ((selection.instance.as_str().into(), folder.into()), account)
            })
        });
        if self.0 == shown {
            return;
        }
        if let Some((place, account)) = shown.clone() {
            let server = server.key.clone();
            // The answer goes into the config.
            drop(run(client, move |core| ask(core, server, place, account)));
        }
        self.0 = shown;
    }
}

/// When the commands and skills of the folder were last found to be others; none before they are
/// known.
#[must_use]
pub fn folder_read_at(
    config: &ServerConfig,
    selection: &Selection,
    folder: &str,
) -> Option<String> {
    let found = workspace(provider(config, &selection.instance)?, folder)?;
    Some(found.checked_at.clone())
}

async fn ask(
    core: Rc<Core>,
    key: ServerKey,
    place: Place,
    account: Account,
) -> Result<(), CommandError> {
    let is_known = core.with(|state| {
        let Some(server) = state.servers.get_mut(&key) else {
            return true;
        };
        let at = crate::time::now();
        let held = server.folders.get(&place);
        if held.is_some_and(|held| held.holds(&account, at)) {
            return true;
        }
        let asked = Asked {
            account,
            at,
            is_answered: false,
        };
        server.folders.insert(place.clone(), asked);
        false
    });
    if is_known {
        return Ok(());
    }
    let input = json!({ "instanceId": &*place.0, "cwd": &*place.1 });
    let answer = call::<methods::ServerRefreshProviders>(&core, &key, &input, true).await;
    let (found, answer) = match answer {
        Ok(answer) => (found(answer.providers, &place), Ok(())),
        Err(error) => (None, Err(error)),
    };
    core.with(|state| {
        let Some((server, changes)) = state.server(&key) else {
            return;
        };
        // What is not known yet is asked for again when the next composer opens there.
        let is_whole =
            |found: &ServerProviderWorkspaceSnapshot| found.slash_commands_pending != Some(true);
        if found.as_ref().is_some_and(is_whole) {
            if let Some(asked) = server.folders.get_mut(&place) {
                asked.is_answered = true;
            }
        } else {
            server.folders.remove(&place);
        }
        let Some((config, found)) = server.config.as_mut().zip(found) else {
            return;
        };
        let (is_new, gone) = put(config, &place.0, found);
        changes.config |= is_new;
        if let Some(gone) = gone {
            server.folders.remove(&(place.0, gone));
        }
    });
    answer
}

fn found(
    providers: Vec<ServerProvider>,
    (account, folder): &Place,
) -> Option<ServerProviderWorkspaceSnapshot> {
    let mut providers = providers.into_iter();
    let provider = providers.find(|provider| provider.instance_id.as_str() == &**account)?;
    let mut folders = provider.workspace_snapshots?.into_iter();
    folders.find(|found| *found.cwd == **folder)
}

/// Keeps what an account found in a folder. Returns whether it is anything new, and the folder that
/// made room for it.
fn put(
    config: &mut Arc<ServerConfig>,
    account: &str,
    found: ServerProviderWorkspaceSnapshot,
) -> (bool, Option<Id>) {
    let of_account = |provider: &ServerProvider| provider.instance_id.as_str() == account;
    let Some(at) = config.providers.iter().position(of_account) else {
        return (false, None);
    };
    let held = config.providers[at].workspace_snapshots.as_deref();
    let is_same = |held: &ServerProviderWorkspaceSnapshot| {
        *held
            == ServerProviderWorkspaceSnapshot {
                checked_at: held.checked_at.clone(),
                ..found.clone()
            }
    };
    if held.into_iter().flatten().any(is_same) {
        return (false, None);
    }
    let provider = &mut Arc::make_mut(config).providers[at];
    let folders = provider.workspace_snapshots.get_or_insert_default();
    folders.retain(|held| held.cwd != found.cwd);
    let gone = (folders.len() >= MAX_FOLDERS).then(|| folders.remove(0).cwd);
    folders.push(found);
    (true, gone.map(Id::from))
}

/// Takes the folders over from the config before: the server leaves them out.
pub(crate) fn keep(before: &ServerConfig, next: &mut ServerConfig) {
    for provider in &mut next.providers {
        if provider.workspace_snapshots.is_none()
            && let Some(before) = before.providers.iter().find(|before| {
                before.instance_id == provider.instance_id && before.driver == provider.driver
            })
        {
            provider
                .workspace_snapshots
                .clone_from(&before.workspace_snapshots);
        }
    }
}
