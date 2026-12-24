//! Password managers that the variables of accounts are read from. The words and rules are in
//! `vanish_client::settings::secrets`.

use nsh_core::prelude::*;
use vanish_client::settings::secrets;
use vanish_client::{Client, ServerKey};

use super::area::{self, Area, At, config};

/// A password manager in the settings of a server.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SecretStore {
    /// Its id, which the variables name.
    pub id: String,
    /// Its name.
    pub label: String,
    /// The 1Password account.
    pub account: Option<String>,
    /// Vanish can read from this kind.
    pub supported: bool,
    /// What reads from it, such as "Claude · API_KEY".
    pub uses: Vec<String>,
}

impl From<secrets::Store> for SecretStore {
    fn from(store: secrets::Store) -> Self {
        Self {
            id: store.id,
            label: store.label,
            supported: store.account.is_some(),
            account: store.account,
            uses: store.uses,
        }
    }
}

/// What is wrong with the fields of the form.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SecretStoreProblem {
    /// With the name.
    pub name: Option<String>,
    /// With the account.
    pub account: Option<String>,
}

thread_local! {
    static STORES: Area<(), Option<Vec<SecretStore>>> =
        area::plain(|changes| changes.config, view);
}

fn view(client: &Client, at: &At, _state: &()) -> Option<Vec<SecretStore>> {
    let server = client.server(&at.server)?;
    let config = server.config.as_ref()?;
    let stores = secrets::stores(&config.settings);
    Some(stores.into_iter().map(SecretStore::from).collect())
}

/// The password managers that accounts read their variables from.
#[module]
pub struct SecretStores;

#[module]
impl SecretStores {
    /// The ones of a server, or null while it has not said its settings.
    pub fn now(server: String) -> Option<Vec<SecretStore>> {
        area::now(&STORES, &At::server(server))
    }

    /// Hears every later state.
    pub fn on_change(
        server: String,
        #[args(stores)] listener: Callback<Option<Vec<SecretStore>>>,
    ) -> Stop {
        area::on_change(&STORES, At::server(server), listener)
    }

    /// What stops these from being saved, or null. `id` is the one they change, null for a new one.
    pub fn problem(
        server: String,
        id: Option<String>,
        name: String,
        account: String,
    ) -> Option<SecretStoreProblem> {
        let config = config(&ServerKey::new(server)).ok()?;
        let problem = secrets::problem(&config.settings, id.as_deref(), &name, &account)?;
        Some(SecretStoreProblem {
            name: problem.name.map(str::to_owned),
            account: problem.account.map(str::to_owned),
        })
    }

    /// Adds a 1Password account, or changes the one with this `id`.
    pub async fn save(
        server: String,
        id: Option<String>,
        name: String,
        account: String,
    ) -> Result<(), String> {
        let server = ServerKey::new(server);
        let patch = secrets::save(&config(&server)?.settings, id.as_deref(), &name, &account)?;
        area::save(server, patch).await
    }

    /// Removes a password manager from the settings. Its secrets stay where they are.
    pub async fn remove(server: String, id: String) -> Result<(), String> {
        area::save(ServerKey::new(server), secrets::remove(&id)?).await
    }
}
